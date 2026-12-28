//! Local app-server transport for metadata and the desktop's persistent queue.
//! The desktop owns execution. Queue writes are issued once, never retried.
use super::{cli, command};
use serde_json::{json, Value};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout},
    time::timeout,
};

const RPC_TIMEOUT: Duration = Duration::from_secs(25);

pub(crate) struct Client {
    child: Child,
    input: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    sequence: u64,
}

// Do not return raw server errors; they can contain paths or message contents.
// Once a write may have reached Codex, only an explicit rejection is definite.
#[derive(Debug, PartialEq)]
enum RpcError {
    Rejected,
    Uncertain,
}

impl RpcError {
    fn write_status(self) -> &'static str {
        match self {
            Self::Rejected => "queue_failed",
            Self::Uncertain => "unconfirmed",
        }
    }
}

async fn reply<R: AsyncBufRead + Unpin>(lines: &mut Lines<R>, id: u64) -> Result<Value, RpcError> {
    loop {
        let line = lines
            .next_line()
            .await
            .ok()
            .flatten()
            .ok_or(RpcError::Uncertain)?;
        let mut frame: Value = serde_json::from_str(&line).map_err(|_| RpcError::Uncertain)?;
        if frame["method"].is_string() {
            // Incoming server requests have their own ID space. Do not approve
            // actions, answer questions or supply credentials on the user's behalf.
            if !frame["id"].is_null() {
                return Err(RpcError::Uncertain);
            }
            continue;
        }
        if frame["id"] != id {
            continue;
        }
        if !frame["error"].is_null() {
            return Err(
                if frame["error"]["code"].is_i64() && frame["result"].is_null() {
                    RpcError::Rejected
                } else {
                    RpcError::Uncertain
                },
            );
        }
        return frame
            .get_mut("result")
            .map(Value::take)
            .ok_or(RpcError::Uncertain);
    }
}

fn page(mut result: Value) -> Result<Vec<Value>, &'static str> {
    let more = !result["nextCursor"].is_null();
    let data = result
        .get_mut("data")
        .and_then(Value::as_array_mut)
        .ok_or("queue_failed")?;
    // A malformed response must never be treated as an empty desktop queue.
    if data.is_empty() && more
        || data.iter().any(|item| {
            item["id"].as_str().is_none_or(|id| id.trim().is_empty())
                || !item["clientUserMessageId"].is_string()
        })
    {
        return Err("queue_failed");
    }
    Ok(std::mem::take(data))
}

fn receipt(result: &Value, message_id: &str) -> Result<String, &'static str> {
    let submission = &result["queuedSubmission"];
    if submission["clientUserMessageId"] != message_id {
        return Err("unconfirmed");
    }
    submission["id"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or("unconfirmed")
}

impl Client {
    pub async fn connect() -> Result<Self, ()> {
        Self::open(false).await
    }

    pub async fn connect_queue() -> Result<Self, ()> {
        Self::open(true).await
    }

    async fn open(queue: bool) -> Result<Self, ()> {
        timeout(RPC_TIMEOUT, async {
            let mut child = command(&cli().await?)
                .arg("app-server")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|_| ())?;
            let mut client = Self {
                input: child.stdin.take().ok_or(())?,
                lines: BufReader::new(child.stdout.take().ok_or(())?).lines(),
                child,
                sequence: 0,
            };
            let mut init = json!({"clientInfo":{"name":"cc_switch_timer","version":"8.2"}});
            if queue {
                init["capabilities"] = json!({"experimentalApi":true});
            }
            client.call("initialize", init).await?;
            client.write(json!({"method":"initialized"})).await?;
            Ok(client)
        })
        .await
        .map_err(|_| ())?
    }

    async fn write(&mut self, frame: Value) -> Result<(), ()> {
        let mut bytes = serde_json::to_vec(&frame).map_err(|_| ())?;
        bytes.push(b'\n');
        self.input.write_all(&bytes).await.map_err(|_| ())
    }

    async fn round_trip(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        timeout(RPC_TIMEOUT, async {
            self.sequence += 1;
            self.write(json!({"id":self.sequence, "method":method, "params":params}))
                .await
                .map_err(|_| RpcError::Uncertain)?;
            reply(&mut self.lines, self.sequence).await
        })
        .await
        .map_err(|_| RpcError::Uncertain)?
    }

    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, ()> {
        self.round_trip(method, params).await.map_err(|_| ())
    }

    pub async fn queued(&mut self, thread_id: &str) -> Result<Vec<Value>, &'static str> {
        let result = self
            .call(
                "thread/queue/list",
                json!({"threadId":thread_id,"limit":100}),
            )
            .await
            .map_err(|_| "queue_failed")?;
        page(result)
    }

    pub async fn enqueue(
        &mut self,
        thread_id: &str,
        message_id: &str,
        prompt: &str,
    ) -> Result<String, &'static str> {
        if thread_id.trim().is_empty() || message_id.trim().is_empty() || prompt.trim().is_empty() {
            return Err("queue_failed");
        }
        let result = self
            .round_trip(
                "thread/queue/add",
                json!({
                    "threadId": thread_id,
                    "clientUserMessageId": message_id,
                    "input": [{"type":"text", "text":prompt}]
                }),
            )
            .await
            .map_err(RpcError::write_status)?;
        receipt(&result, message_id)
    }

    // The caller has checked the submission's clientUserMessageId. Delete only
    // that exact queue entry, and do not infer success if it already disappeared.
    pub async fn withdraw(&mut self, thread_id: &str, queue_id: &str) -> Result<(), &'static str> {
        if thread_id.trim().is_empty() || queue_id.trim().is_empty() {
            return Err("queue_failed");
        }
        let result = self
            .round_trip(
                "thread/queue/delete",
                json!({
                    "threadId":thread_id, "queuedSubmissionId":queue_id
                }),
            )
            .await
            .map_err(RpcError::write_status)?;
        match result["deleted"].as_bool() {
            Some(true) => Ok(()),
            Some(false) => Err("queue_failed"),
            None => Err("unconfirmed"),
        }
    }

    pub async fn close(mut self) {
        // Drain final events to avoid blocking shutdown on a full pipe. Only
        // the private stdio child spawned in open() is owned by this client.
        drop(self.input);
        let mut output = self.lines.into_inner();
        let mut sink = tokio::io::sink();
        let _ = timeout(Duration::from_secs(4), async {
            tokio::select! {
                _ = self.child.wait() => {}
                _ = tokio::io::copy(&mut output, &mut sink) => {
                    let _ = self.child.wait().await;
                }
            }
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_queue_is_distinct_from_an_unreadable_page() {
        assert!(page(json!({"data":[], "nextCursor":null}))
            .unwrap()
            .is_empty());
        for bad in [
            json!({}),
            json!("invalid page"),
            json!({"data":null}),
            json!({"data":[], "nextCursor":"more"}),
            json!({"data":[{"clientUserMessageId":"message"}]}),
            json!({"data":[{"id":"  ", "clientUserMessageId":"message"}]}),
            json!({"data":[{"id":123, "clientUserMessageId":"message"}]}),
        ] {
            assert_eq!(page(bad), Err("queue_failed"));
        }
    }

    #[test]
    fn first_page_keeps_identifiers_for_ownership_checks() {
        let entry = json!({"id":"q1","clientUserMessageId":"m1","input":[]});
        assert_eq!(
            page(json!({"data":[entry], "nextCursor":"more"})),
            Ok(vec![entry])
        );
    }

    #[test]
    fn add_receipt_must_match_the_submitted_message() {
        let valid = json!({"queuedSubmission":{"clientUserMessageId":"ours","id":"q1"}});
        assert_eq!(receipt(&valid, "ours"), Ok(String::from("q1")));
        assert_eq!(receipt(&valid, "another"), Err("unconfirmed"));
        for bad in [
            json!({}),
            json!({"queuedSubmission":{"id":"q1"}}),
            json!({"queuedSubmission":{"clientUserMessageId":"ours","id":" "}}),
        ] {
            assert_eq!(receipt(&bad, "ours"), Err("unconfirmed"));
        }
    }

    #[tokio::test]
    async fn matches_receipt_despite_earlier_events_and_unrelated_errors() {
        let notice = json!({"method":"thread/queue/changed","params":{"threadId":"example"}});
        let stale = json!({"id":2,"error":{"code":-32600}});
        let valid = json!({"id":3,"result":{"deleted":true}});
        let frames = format!("{notice}\n{stale}\n{valid}");
        assert_eq!(
            reply(&mut frames.as_bytes().lines(), 3).await,
            Ok(valid["result"].clone())
        );
    }

    #[tokio::test]
    async fn only_explicit_rejection_is_a_definite_failure() {
        let rejection =
            json!({"id":3,"error":{"code":-32601,"message":"method not found"}}).to_string();
        let error = reply(&mut rejection.as_bytes().lines(), 3)
            .await
            .unwrap_err();
        assert_eq!(error.write_status(), "queue_failed");
        for frames in [
            String::new(),
            "invalid".to_string(),
            json!({"id":3}).to_string(),
            json!({"id":3,"error":true}).to_string(),
            json!({"id":3,"error":{"code":-1},"result":{"deleted":true}}).to_string(),
            json!({"id":3,"method":"item/tool/requestUserInput","params":{}}).to_string(),
        ] {
            let error = reply(&mut frames.as_bytes().lines(), 3).await.unwrap_err();
            assert_eq!(error.write_status(), "unconfirmed");
        }
    }
}
