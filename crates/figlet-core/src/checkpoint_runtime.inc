// Generated replay runtime. Only deterministic, pure computation and recorded approvals.
// Persistence and authentication belong to the host. No provider/tool side effects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateError {
    BadCheckpoint,
    WrongVersion,
    WrongPlan,
    WrongApproval,
    ConflictingAnswer,
    Divergence,
    TooLarge,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub version: String,
    pub run_id: String,
    pub plan: String,
    pub step: String,
    pub prompt: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Run<T> {
    Waiting(ApprovalRequest),
    Done(T),
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Halt {
    Waiting(ApprovalRequest),
    Error(StateError),
}
const MAX: usize = 1_048_576;
const MAX_ENTRIES: usize = 4096;

trait Codec: Sized {
    fn encode(&self, out: &mut Vec<u8>) -> Result<(), StateError>;
    fn decode(input: &mut &[u8]) -> Result<Self, StateError>;
}
fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8], StateError> {
    if n > input.len() {
        return Err(StateError::BadCheckpoint);
    }
    let (a, b) = input.split_at(n);
    *input = b;
    Ok(a)
}
fn size(out: &mut Vec<u8>, n: usize) -> Result<(), StateError> {
    if n > MAX {
        return Err(StateError::TooLarge);
    }
    out.extend_from_slice(&(n as u32).to_le_bytes());
    Ok(())
}
fn length(input: &mut &[u8]) -> Result<usize, StateError> {
    let n = u32::from_le_bytes(
        take(input, 4)?
            .try_into()
            .map_err(|_| StateError::BadCheckpoint)?,
    ) as usize;
    if n > MAX {
        Err(StateError::TooLarge)
    } else {
        Ok(n)
    }
}
fn encode_bytes(v: &[u8], out: &mut Vec<u8>) -> Result<(), StateError> {
    size(out, v.len())?;
    out.extend_from_slice(v);
    if out.len() > MAX {
        Err(StateError::TooLarge)
    } else {
        Ok(())
    }
}
fn decode_bytes(input: &mut &[u8]) -> Result<Vec<u8>, StateError> {
    let n = length(input)?;
    Ok(take(input, n)?.to_vec())
}
impl Codec for String {
    fn encode(&self, out: &mut Vec<u8>) -> Result<(), StateError> {
        encode_bytes(self.as_bytes(), out)
    }
    fn decode(input: &mut &[u8]) -> Result<Self, StateError> {
        String::from_utf8(decode_bytes(input)?).map_err(|_| StateError::BadCheckpoint)
    }
}
impl Codec for bool {
    fn encode(&self, out: &mut Vec<u8>) -> Result<(), StateError> {
        out.push(u8::from(*self));
        Ok(())
    }
    fn decode(input: &mut &[u8]) -> Result<Self, StateError> {
        match take(input, 1)?[0] {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(StateError::BadCheckpoint),
        }
    }
}
impl Codec for i64 {
    fn encode(&self, out: &mut Vec<u8>) -> Result<(), StateError> {
        if self.unsigned_abs() > 9_007_199_254_740_991 {
            return Err(StateError::BadCheckpoint);
        }
        out.extend_from_slice(&self.to_le_bytes());
        Ok(())
    }
    fn decode(input: &mut &[u8]) -> Result<Self, StateError> {
        let v = Self::from_le_bytes(
            take(input, 8)?
                .try_into()
                .map_err(|_| StateError::BadCheckpoint)?,
        );
        if v.unsigned_abs() > 9_007_199_254_740_991 {
            Err(StateError::BadCheckpoint)
        } else {
            Ok(v)
        }
    }
}
fn pack<T: Codec>(value: &T) -> Result<Vec<u8>, StateError> {
    let mut out = Vec::new();
    value.encode(&mut out)?;
    if out.len() > MAX {
        Err(StateError::TooLarge)
    } else {
        Ok(out)
    }
}
fn unpack<T: Codec>(bytes: &[u8]) -> Result<T, StateError> {
    let mut input = bytes;
    let value = T::decode(&mut input)?;
    if !input.is_empty() {
        Err(StateError::BadCheckpoint)
    } else {
        Ok(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    version: String,
    run_id: String,
    plan: String,
    input: Vec<u8>,
    answers: std::collections::BTreeMap<String, (String, bool)>,
    pending: Option<(String, String)>,
    completed: Option<Vec<u8>>,
}
impl Checkpoint {
    fn start<T: Codec>(run_id: String, plan: &str, input: T) -> Result<Self, StateError> {
        if run_id.is_empty() || run_id.len() > 256 {
            return Err(StateError::BadCheckpoint);
        }
        Ok(Self {
            version: PLAN_VERSION.to_owned(),
            run_id,
            plan: plan.to_owned(),
            input: pack(&input)?,
            answers: Default::default(),
            pending: None,
            completed: None,
        })
    }
    fn request(&self, step: &str, prompt: &str) -> ApprovalRequest {
        ApprovalRequest {
            version: self.version.clone(),
            run_id: self.run_id.clone(),
            plan: self.plan.clone(),
            step: step.to_owned(),
            prompt: prompt.to_owned(),
        }
    }
    pub fn pending(&self) -> Option<ApprovalRequest> {
        self.pending.as_ref().map(|(s, p)| self.request(s, p))
    }
    pub fn answer(&mut self, request: &ApprovalRequest, accepted: bool) -> Result<(), StateError> {
        if request.version != self.version
            || request.run_id != self.run_id
            || request.plan != self.plan
            || self.version != PLAN_VERSION
        {
            return Err(StateError::WrongApproval);
        }
        if let Some((prompt, old)) = self.answers.get(&request.step) {
            return if prompt == &request.prompt && *old == accepted {
                Ok(())
            } else {
                Err(StateError::ConflictingAnswer)
            };
        }
        if self.completed.is_some()
            || self.pending.as_ref() != Some(&(request.step.clone(), request.prompt.clone()))
        {
            return Err(StateError::WrongApproval);
        }
        if self.answers.len() >= MAX_ENTRIES {
            return Err(StateError::TooLarge);
        }
        let mut next = self.clone();
        next.answers
            .insert(request.step.clone(), (request.prompt.clone(), accepted));
        next.pending = None;
        next.to_bytes()?;
        *self = next;
        Ok(())
    }
    pub fn to_bytes(&self) -> Result<Vec<u8>, StateError> {
        let mut out = b"FIGR1".to_vec();
        self.version.encode(&mut out)?;
        self.run_id.encode(&mut out)?;
        self.plan.encode(&mut out)?;
        encode_bytes(&self.input, &mut out)?;
        size(&mut out, self.answers.len())?;
        for (step, (prompt, answer)) in &self.answers {
            step.encode(&mut out)?;
            prompt.encode(&mut out)?;
            answer.encode(&mut out)?;
        }
        self.pending.is_some().encode(&mut out)?;
        if let Some((s, p)) = &self.pending {
            s.encode(&mut out)?;
            p.encode(&mut out)?;
        }
        self.completed.is_some().encode(&mut out)?;
        if let Some(v) = &self.completed {
            encode_bytes(v, &mut out)?;
        }
        if out.len() > MAX {
            Err(StateError::TooLarge)
        } else {
            Ok(out)
        }
    }
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, StateError> {
        if bytes.len() > MAX {
            return Err(StateError::TooLarge);
        }
        let mut input = bytes;
        if take(&mut input, 5)? != b"FIGR1" {
            return Err(StateError::BadCheckpoint);
        }
        let version = String::decode(&mut input)?;
        if version != PLAN_VERSION {
            return Err(StateError::WrongVersion);
        }
        let run_id = String::decode(&mut input)?;
        let plan = String::decode(&mut input)?;
        let original = decode_bytes(&mut input)?;
        if run_id.is_empty() || run_id.len() > 256 {
            return Err(StateError::BadCheckpoint);
        }
        let count = length(&mut input)?;
        if count > MAX_ENTRIES {
            return Err(StateError::TooLarge);
        }
        let mut answers = std::collections::BTreeMap::new();
        for _ in 0..count {
            let step = String::decode(&mut input)?;
            let prompt = String::decode(&mut input)?;
            let answer = bool::decode(&mut input)?;
            if answers.insert(step, (prompt, answer)).is_some() {
                return Err(StateError::BadCheckpoint);
            }
        }
        let pending = if bool::decode(&mut input)? {
            Some((String::decode(&mut input)?, String::decode(&mut input)?))
        } else {
            None
        };
        let completed = if bool::decode(&mut input)? {
            Some(decode_bytes(&mut input)?)
        } else {
            None
        };
        if !input.is_empty()
            || pending
                .as_ref()
                .is_some_and(|(s, _)| answers.contains_key(s))
            || (pending.is_some() && completed.is_some())
        {
            return Err(StateError::BadCheckpoint);
        }
        Ok(Self {
            version,
            run_id,
            plan,
            input: original,
            answers,
            pending,
            completed,
        })
    }
}
struct Replay<'a> {
    checkpoint: &'a mut Checkpoint,
    visited: std::collections::BTreeSet<String>,
}
impl Replay<'_> {
    fn approval(&mut self, step: String, prompt: String) -> Result<bool, Halt> {
        if !self.visited.insert(step.clone()) {
            return Err(Halt::Error(StateError::Divergence));
        }
        if let Some((recorded, answer)) = self.checkpoint.answers.get(&step) {
            if recorded != &prompt {
                return Err(Halt::Error(StateError::Divergence));
            }
            return Ok(*answer);
        }
        if self
            .checkpoint
            .pending
            .as_ref()
            .is_some_and(|v| v != &(step.clone(), prompt.clone()))
        {
            return Err(Halt::Error(StateError::Divergence));
        }
        self.checkpoint.pending = Some((step.clone(), prompt.clone()));
        Err(Halt::Waiting(self.checkpoint.request(&step, &prompt)))
    }
}
fn advance<I: Codec, O: Codec>(
    checkpoint: &mut Checkpoint,
    plan: &str,
    run: fn(I, &mut Replay<'_>, &str) -> Result<O, Halt>,
) -> Result<Run<O>, StateError> {
    if checkpoint.version != PLAN_VERSION {
        return Err(StateError::WrongVersion);
    }
    if checkpoint.plan != plan {
        return Err(StateError::WrongPlan);
    }
    if let Some(out) = &checkpoint.completed {
        return Ok(Run::Done(unpack(out)?));
    }
    let input = unpack(&checkpoint.input)?;
    // Work on a copy: no mutation on an invalid/rejected transition.
    let mut next = checkpoint.clone();
    let mut replay = Replay {
        checkpoint: &mut next,
        visited: Default::default(),
    };
    let result = run(input, &mut replay, plan);
    if replay
        .checkpoint
        .answers
        .keys()
        .any(|key| !replay.visited.contains(key))
    {
        return Err(StateError::Divergence);
    }
    let outcome = match result {
        Ok(value) => {
            if replay.checkpoint.pending.is_some() {
                return Err(StateError::Divergence);
            }
            replay.checkpoint.completed = Some(pack(&value)?);
            Run::Done(value)
        }
        Err(Halt::Waiting(request)) => Run::Waiting(request),
        Err(Halt::Error(e)) => return Err(e),
    };
    next.to_bytes()?;
    *checkpoint = next;
    Ok(outcome)
}
