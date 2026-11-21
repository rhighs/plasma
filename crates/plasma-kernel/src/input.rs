use plasma_store::NewEvent;
use serde_json::{Value, json};

use crate::{Admission, Kernel, Result, ev};

impl Kernel {
    pub async fn input(&self, sid: &str, rid: &str) -> Result<Option<Value>> {
        self.session(sid)?;
        let (sid, rid) = (sid.to_owned(), rid.to_owned());
        self.query(move |r| Ok(r.input(&sid, &rid)?.val)).await
    }

    pub(crate) async fn input_admitted(
        &self,
        sid: &str,
        rid: &str,
        admission: Admission,
        steer: bool,
    ) -> Result<()> {
        let disposition = match admission {
            Admission::Started => "started",
            Admission::Queued(_) if steer => "steering",
            Admission::Queued(_) => "queued",
            Admission::Duplicate => return Ok(()),
        };
        self.append(vec![ev(
            sid,
            plasma_store::input::UPDATED,
            json!({ "request_id": rid, "admission": disposition }),
        )])
        .await?;
        Ok(())
    }

    pub(crate) async fn consume_inputs(
        &self,
        sid: &str,
        turn_id: &str,
        step_id: &str,
    ) -> Result<()> {
        self.settle_inputs(sid, turn_id, Some(step_id)).await
    }

    pub(crate) async fn finish_inputs(&self, sid: &str, turn_id: &str) -> Result<()> {
        self.settle_inputs(sid, turn_id, None).await
    }

    async fn settle_inputs(&self, sid: &str, turn_id: &str, step_id: Option<&str>) -> Result<()> {
        let s = sid.to_owned();
        let pending = self.query(move |r| Ok(r.delivered(&s)?)).await?;
        let events = pending
            .into_iter()
            .map(|rid| match step_id {
                Some(step) => ev(
                    sid,
                    plasma_store::input::UPDATED,
                    json!({"request_id":rid,"state":"consumed","firstStepID":step,"turnID":turn_id}),
                ),
                None => rejected(sid, &rid),
            })
            .collect::<Vec<_>>();
        if !events.is_empty() {
            self.append(events).await?;
        }
        Ok(())
    }
}

/// The receipt of a prompt whose turn failed before it was delivered.
pub(crate) fn failed(sid: &str, rid: &str, turn_id: &str, message: &str) -> NewEvent {
    ev(
        sid,
        plasma_store::input::UPDATED,
        json!({"request_id":rid,"state":"rejected","turnID":turn_id,"reason":{
            "type":"turnFailed", "message":message
        }}),
    )
}

pub(crate) fn rejected(sid: &str, rid: &str) -> NewEvent {
    ev(
        sid,
        plasma_store::input::UPDATED,
        json!({"request_id":rid,"state":"rejected","reason":{
            "type":"turnEnded", "message":"Turn ended before provider dispatch."
        }}),
    )
}

/// The input of a skill whose expansion a restart cut off: it was never sent
/// to the model, and nothing runs it again.
pub(crate) fn restarted(sid: &str, rid: &str) -> NewEvent {
    ev(
        sid,
        plasma_store::input::UPDATED,
        json!({"request_id":rid,"state":"rejected","reason":{
            "type":"restart", "message":"Server restarted before provider dispatch."
        }}),
    )
}
