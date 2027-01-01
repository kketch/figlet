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
