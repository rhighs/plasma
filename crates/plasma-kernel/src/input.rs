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
        let turn = turn_id.to_owned();
        let pending = self
            .query(move |r| {
                let mut pending = Vec::new();
                for e in r.aggregate(&s)? {
                    if e.kind != crate::kind::PROMPT_QUEUED {
                        continue;
                    }
                    let Some(rid) = e.data["request_id"].as_str() else {
                        continue;
                    };
                    if let Some(input) = r.input(&s, rid)?.val
                        && input["state"] == "delivered"
                        && input["turnID"] == turn
                    {
                        pending.push(rid.to_owned());
                    }
                }
                Ok(pending)
            })
            .await?;
        let events = pending
            .into_iter()
            .map(|rid| {
                let delta = if let Some(step) = step_id {
                    json!({"request_id":rid,"state":"consumed","firstStepID":step})
                } else {
                    json!({"request_id":rid,"state":"rejected","reason":{
                        "type":"turnEnded", "message":"Turn ended before provider dispatch."
                    }})
                };
                ev(sid, plasma_store::input::UPDATED, delta)
            })
            .collect::<Vec<_>>();
        if !events.is_empty() {
            self.append(events).await?;
        }
        Ok(())
    }
}
