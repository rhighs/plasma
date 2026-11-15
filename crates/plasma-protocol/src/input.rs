use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InputReceipt {
    #[serde(rename = "sessionID")]
    pub session_id: String,
    #[serde(rename = "requestID")]
    pub request_id: String,
    pub revision: u64,
    pub intent: InputIntent,
    pub state: InputState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission: Option<InputAdmission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_delivery: Option<InputDelivery>,
    #[serde(default, rename = "messageID", skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, rename = "turnID", skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(
        default,
        rename = "firstStepID",
        skip_serializing_if = "Option::is_none"
    )]
    pub first_step_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<InputReason>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InputIntent {
    Steer,
    Queue,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InputAdmission {
    Started,
    Steering,
    Queued,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InputDelivery {
    Steer,
    NextTurn,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InputState {
    Admitted,
    Delivered,
    Consumed,
    Cancelled,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InputReason {
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
}
