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

