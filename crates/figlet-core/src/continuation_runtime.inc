// No original input or replay function is retained outside the generated typed
// enum. A wait contains its already evaluated prompt and continuation frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    run_id: String,
    state: State,
    answers: std::collections::BTreeMap<String, (String, bool)>,
    executed: i64,
}
impl Checkpoint {
    fn start(run_id: String, state: State) -> Result<Self, StateError> {
        if run_id.is_empty() || run_id.len() > 256 {
            return Err(StateError::BadCheckpoint);
        }
        let checkpoint = Self { run_id, state, answers:Default::default(), executed:0 };
        checkpoint.to_bytes()?;
        Ok(checkpoint)
    }
    fn request(&self, step:&str,prompt:&str)->ApprovalRequest {
        ApprovalRequest { version:PLAN_VERSION.to_owned(), run_id:self.run_id.clone(), plan:PLAN_NAME.to_owned(), step:step.to_owned(), prompt:prompt.to_owned() }
    }
    pub fn pending(&self)->Option<ApprovalRequest> {
        self.state.pending().map(|(s,p)| self.request(s,p))
    }
    pub fn executed_nodes(&self)->i64 { self.executed }
    pub fn answer(&mut self, request:&ApprovalRequest, accepted:bool)->Result<(),StateError> {
        if request.version != PLAN_VERSION || request.run_id != self.run_id || request.plan != PLAN_NAME || !known_step(&request.step) {
            return Err(StateError::WrongApproval);
        }
        if let Some((prompt,old))=self.answers.get(&request.step) {
            return if prompt == &request.prompt && *old == accepted { Ok(()) } else { Err(StateError::ConflictingAnswer) };
        }
        if self.pending().as_ref() != Some(request) { return Err(StateError::WrongApproval); }
        if self.answers.len() >= MAX_ENTRIES { return Err(StateError::TooLarge); }
        let mut next=self.clone();
        // Receipt acceptance advances the actual continuation, not a log for replay.
        next.state=next.state.accept(accepted)?;
        next.answers.insert(request.step.clone(),(request.prompt.clone(),accepted));
        next.to_bytes()?;
        *self=next;
        Ok(())
    }
    fn advance(&mut self)->Result<Run<PlanOutput>,StateError> {
        let mut next=self.clone();
        let outcome=loop {
            if let Some(req)=next.pending() { break Run::Waiting(req); }
            if let State::Done(value)=&next.state { break Run::Done(value.clone()); }
            if next.executed >= NODE_COUNT { return Err(StateError::Divergence); }
            next.state=next.state.step()?;
            next.executed+=1;
        };
        next.to_bytes()?;
        *self=next;
        Ok(outcome)
    }
    pub fn to_bytes(&self)->Result<Vec<u8>,StateError> {
        let mut out=b"FIGC1".to_vec();
        PLAN_VERSION.to_owned().encode(&mut out)?;
        self.run_id.encode(&mut out)?;
        self.executed.encode(&mut out)?;
        size(&mut out,self.answers.len())?;
        for (step,(prompt,answer)) in &self.answers {
            step.encode(&mut out)?;
            prompt.encode(&mut out)?;
            answer.encode(&mut out)?;
        }
        self.state.encode(&mut out)?;
        if out.len()>MAX { return Err(StateError::TooLarge); }
        Ok(out)
    }
    pub fn from_bytes(bytes:&[u8])->Result<Self,StateError> {
        if bytes.len()>MAX { return Err(StateError::TooLarge); }
        let mut input=bytes;
        if take(&mut input,5)? != b"FIGC1" { return Err(StateError::BadCheckpoint); }
        let version=String::decode(&mut input)?;
        if version!=PLAN_VERSION { return Err(StateError::WrongVersion); }
        let run_id=String::decode(&mut input)?;
        let executed=i64::decode(&mut input)?;
        if run_id.is_empty() || run_id.len()>256 || !(0..=NODE_COUNT).contains(&executed) { return Err(StateError::BadCheckpoint); }
        let count=length(&mut input)?;
        if count>MAX_ENTRIES || count as i64>executed { return Err(StateError::BadCheckpoint); }
        let mut answers=std::collections::BTreeMap::new();
        for _ in 0..count {
            let step=String::decode(&mut input)?;
            let prompt=String::decode(&mut input)?;
            let answer=bool::decode(&mut input)?;
            if !known_step(&step) || answers.insert(step,(prompt,answer)).is_some() { return Err(StateError::BadCheckpoint); }
        }
        let state=State::decode(&mut input)?;
        if !input.is_empty() || state.pending().is_some_and(|(s,_)|answers.contains_key(s)) { return Err(StateError::BadCheckpoint); }
        Ok(Self { run_id,state,answers,executed })
    }
}
