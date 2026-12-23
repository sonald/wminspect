//! Decision services that speak the System One protocol: one state, several typed
//! questions, a probability for every declared answer. The hosted one is Jev; servers for
//! local checkpoints take the same requests.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{Map, Value as Json, json};

use super::{Backend, Deliver, Pool};
use crate::core::facts::{Fact, Value};
use crate::dsl::v2::ast::Ask;
use crate::runtime::{Answer, Content, Outcome, ProviderError, Request, Verdict};

/// The way out every question gets. Without it a model has to pick one of the answers,
/// however little it knows.
const INSUFFICIENT: &str = "insufficient_evidence";

/// What the ends of a score and the steps between them mean.
const LEVELS: [&str; 5] = [
    "not at all",
    "slightly",
    "moderately",
    "strongly",
    "completely",
];

/// Requests that wait at most, across all workers. A crowded desktop raises more than a hundred
/// questions at once when it is listed; what a window no longer needs leaves the queue early.
const CAPACITY: usize = 256;

/// Longest error message passed on.
const MAX_MESSAGE: usize = 160;

#[derive(Clone)]
pub struct Service {
    pub url: String,
    pub model: String,
    pub key: Option<String>,
    pub timeout: Duration,
    /// Calls the service takes at a time.
    pub workers: usize,
}

/// Does everything sent there stay on this machine?
pub fn is_loopback(url: &str) -> bool {
    let rest = url.strip_prefix("http://");
    let Some(rest) = rest.or_else(|| url.strip_prefix("https://")) else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    // Anything before an @ is a login, not a host.
    !authority.contains('@')
        && (host == "localhost"
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback()))
}

impl Service {
    pub fn start(self, deliver: Deliver) -> Pool {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(self.timeout))
            // What is sent is meant for this address only.
            .max_redirects(0)
            .max_redirects_will_error(false);
        // A proxy is for the way out.
        let config = match is_loopback(&self.url) {
            true => config.proxy(None),
            false => config,
        };
        let workers = self.workers;
        let client = Client {
            agent: config.build().new_agent(),
            service: self,
            refused: OnceLock::new(),
        };
        Pool::start(Arc::new(client), workers, CAPACITY, deliver)
    }
}

struct Client {
    agent: ureq::Agent,
    service: Service,
    /// Why the service will not have us. It is not asked again after that.
    refused: OnceLock<ProviderError>,
}

impl Backend for Client {
    fn answer(&self, batch: &[Request]) -> Vec<Outcome> {
        let failed = |error: ProviderError| vec![Outcome::Failed(error); batch.len()];
        if let Some(error) = self.refused.get() {
            return failed(error.clone());
        }
        match self.call(batch) {
            Ok(reply) => batch
                .iter()
                .enumerate()
                .map(|(number, request)| {
                    decode(request, &reply["answers"][id(number)], &reply["model"])
                        .map_or_else(Outcome::Failed, Outcome::Answer)
                })
                .collect(),
            Err(error) => {
                if matches!(error, ProviderError::Refused(_)) {
                    let _ = self.refused.set(error.clone());
                }
                failed(error)
            }
        }
    }
}

impl Client {
    fn call(&self, batch: &[Request]) -> Result<Json, ProviderError> {
        let body = encode(&self.service.model, batch);
        let mut request = self.agent.post(&self.service.url);
        if let Some(key) = &self.service.key {
            request = request.header("Authorization", format!("Bearer {key}"));
        }
        let unreachable = |error: ureq::Error| match error {
            ureq::Error::Timeout(_) => ProviderError::Timeout,
            error => ProviderError::Disconnected(brief(&error.to_string(), &body)),
        };
        let mut response = request.send_json(&body).map_err(unreachable)?;
        let status = response.status().as_u16();
        let reply = response.body_mut().read_to_string().map_err(unreachable)?;
        let reply: Option<Json> = serde_json::from_str(&reply).ok();
        if status != 200 {
            return Err(failure(status, reply.as_ref(), &body));
        }
        match reply {
            Some(reply) if reply["answers"].is_object() => Ok(reply),
            _ => Err(ProviderError::Protocol("a reply without answers".into())),
        }
    }
}

fn id(number: usize) -> String {
    format!("q{number}")
}

/// What an unsuccessful status means for this question and the next ones.
fn failure(status: u16, reply: Option<&Json>, body: &Json) -> ProviderError {
    let message = reply.and_then(|reply| {
        let error = &reply["error"];
        error["message"].as_str().or(error.as_str())
    });
    let mut detail = format!("HTTP {status}");
    if let Some(message) = message {
        detail += &format!(": {}", brief(message, body));
    }
    match status {
        408 | 504 => ProviderError::Timeout,
        429 | 503 | 529 => ProviderError::Overloaded,
        400 | 413 | 422 => ProviderError::Protocol(detail),
        500.. => ProviderError::Disconnected(detail),
        // Credentials, credits, region, address: asking again will not help.
        _ => ProviderError::Refused(detail),
    }
}

/// An error message that is short and does not repeat what was asked about. Errors end up
/// in places the inputs may not go to.
fn brief(message: &str, body: &Json) -> String {
    fn repeats(message: &str, value: &Json) -> bool {
        match value {
            Json::String(text) => text.chars().count() > 3 && message.contains(text.as_str()),
            Json::Array(items) => items.iter().any(|item| repeats(message, item)),
            Json::Object(items) => items.values().any(|item| repeats(message, item)),
            _ => false,
        }
    }
    if repeats(message, &body["state"]) {
        return "(the message repeats the inputs)".to_string();
    }
    message.chars().take(MAX_MESSAGE).collect()
}

/// What the model is shown.
pub fn state(request: &Request) -> Json {
    let inputs = request.inputs.iter();
    let inputs = inputs.map(|input| (input.name.clone(), describe(&input.content)));
    Json::Object(inputs.collect())
}

fn encode(model: &str, batch: &[Request]) -> Json {
    // A batch shares its inputs.
    let state = state(&batch[0]);
    let questions: Map<String, Json> = batch
        .iter()
        .enumerate()
        .map(|(number, request)| (id(number), question(request)))
        .collect();
    json!({ "model": model, "state": state, "questions": questions })
}

/// What it is asked about that, and the answers it can give.
pub fn question(request: &Request) -> Json {
    let mut criteria: Map<String, Json> = match request.ask {
        Ask::Score => {
            return json!({
                "type": "score",
                "instructions": request.prompt,
                "criteria": LEVELS,
            });
        }
        Ask::Decide => ["yes", "no"]
            .map(|name| (name.to_string(), Json::Null))
            .into_iter()
            .collect(),
        Ask::Choose => {
            let options = request.options.iter();
            options.map(|name| (name.clone(), Json::Null)).collect()
        }
    };
    criteria
        .entry(INSUFFICIENT)
        .or_insert_with(|| "the state does not tell".into());
    json!({ "type": "choice", "instructions": request.prompt, "criteria": criteria })
}

/// Values as they are, and what is missing as an object, which no value can be.
fn describe(content: &Content) -> Json {
    let events = match content {
        Content::Fact(Fact::Missing(reason)) => return json!({ "unknown": reason.code() }),
        Content::Fact(Fact::Known(value)) => return plain(value),
        Content::Events(events) => events,
    };
    let lines = events.iter().map(|line| {
        let mut text = Map::new();
        text.insert("ago_ms".into(), line.ago_ms.into());
        text.insert("event".into(), line.kind.name().into());
        text.insert("window".into(), line.window.clone().into());
        if let Some(title) = &line.title {
            text.insert("title".into(), plain(title));
        }
        if let Some(app) = &line.app {
            text.insert("app".into(), app.clone().into());
        }
        if let Some((width, height)) = line.size {
            text.insert("size".into(), format!("{width}x{height}").into());
        }
        Json::Object(text)
    });
    lines.collect()
}

fn plain(value: &Value) -> Json {
    match value {
        Value::Bool(value) => (*value).into(),
        Value::Int(value) => (*value).into(),
        Value::Num(value) => json!(value),
        Value::Str(text) | Value::Sym(text) => text.clone().into(),
        Value::Set(items) => items.clone().into(),
        Value::Id(_) | Value::Duration(_) => value.to_string().into(),
        Value::Redacted(_) => json!({ "unknown": "redacted" }),
    }
}

/// An answer in the words, or on the scale, that the service uses.
pub fn spoken(verdict: &Verdict) -> Json {
    match verdict {
        Verdict::Choice(choice) => choice.clone().into(),
        Verdict::Bool(true) => "yes".into(),
        Verdict::Bool(false) => "no".into(),
        Verdict::Score(score) => json!(score * (LEVELS.len() - 1) as f64),
        Verdict::Abstain => INSUFFICIENT.into(),
    }
}

/// Accept only what the question allows for.
fn decode(request: &Request, answer: &Json, model: &Json) -> Result<Answer, ProviderError> {
    let protocol = |message: &str| ProviderError::Protocol(message.to_string());
    let confidence = answer["confidence"]
        .as_f64()
        .filter(|value| (0.0..=1.0).contains(value))
        .ok_or_else(|| protocol("an answer without a valid confidence"))?;
    let verdict = if request.ask == Ask::Score {
        let highest = (LEVELS.len() - 1) as f64;
        let score = answer["score"]
            .as_f64()
            .filter(|value| (0.0..=highest).contains(value))
            .ok_or_else(|| protocol("a score outside its range"))?;
        Verdict::Score(score / highest)
    } else {
        let choice = answer["choice"].as_str();
        let choice = choice.ok_or_else(|| protocol("an answer without a choice"))?;
        match request.ask {
            Ask::Choose if request.options.iter().any(|option| option == choice) => {
                Verdict::Choice(choice.to_string())
            }
            Ask::Decide if matches!(choice, "yes" | "no") => Verdict::Bool(choice == "yes"),
            _ if choice == INSUFFICIENT => Verdict::Abstain,
            _ => return Err(protocol("an undeclared option")),
        }
    };
    Ok(Answer {
        verdict,
        confidence: Some(confidence),
        model: model.as_str().map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, channel};
    use std::thread;

    use super::*;
    use crate::core::facts::{EventKind, Reason};
    use crate::providers::DecisionProvider;
    use crate::runtime::{Completion, EventLine, Projected};

    fn request(id: u64, ask: Ask, title: &str) -> Request {
        let fact = |name: &str, fact| Projected {
            name: name.into(),
            content: Content::Fact(fact),
        };
        Request {
            id,
            name: "q".into(),
            ask,
            prompt: "what is it".into(),
            options: vec!["save".into(), "other".into()],
            inputs: vec![
                fact("window.title", Fact::Known(Value::str(title))),
                fact("wm.class", Fact::Missing(Reason::NotSet)),
            ],
        }
    }

    /// Serves the given replies, one per connection, and passes on what it was sent.
    fn server(replies: Vec<(u16, String)>) -> (String, Receiver<(String, Json)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
        let (sender, requests) = channel();
        thread::spawn(move || {
            for (status, reply) in replies {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let (mut head, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    head += &line;
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let body = serde_json::from_slice(&body).unwrap();
                write!(
                    reader.get_mut(),
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
                sender.send((head, body)).unwrap();
            }
        });
        (url, requests)
    }

    fn start(url: &str, key: Option<&str>) -> (Pool, Receiver<Completion>) {
        let (sender, completions) = channel();
        let sender = Mutex::new(sender);
        let service = Service {
            url: url.into(),
            model: "m".into(),
            key: key.map(str::to_string),
            timeout: Duration::from_secs(5),
            workers: 1,
        };
        let deliver = Box::new(move |completion| {
            let _ = sender.lock().unwrap().send(completion);
        });
        (service.start(deliver), completions)
    }

    #[test]
    fn questions_about_one_window_share_a_call() {
        let reply = json!({"model": "m-2", "answers": {
            "q0": {"type": "choice", "choice": "save", "confidence": 0.9},
            "q1": {"type": "choice", "choice": "no", "confidence": 0.8},
            "q2": {"type": "score", "score": 3.0, "confidence": 0.7},
            "q3": {"type": "choice", "choice": INSUFFICIENT, "confidence": 0.6},
        }});
        let (url, requests) = server(vec![(200, reply.to_string())]);
        let (pool, completions) = start(&url, Some("secret"));
        let asks = [Ask::Choose, Ask::Decide, Ask::Score, Ask::Choose];
        let batch = asks.iter().zip(1..).map(|(ask, id)| request(id, *ask, "a"));
        pool.submit(batch.collect()).unwrap();
        let (head, body) = requests.recv().unwrap();
        assert!(head.to_lowercase().contains("authorization: bearer secret"));
        assert_eq!(
            body["state"],
            json!({"window.title": "a", "wm.class": {"unknown": "not_set"}})
        );
        let options = body["questions"]["q0"]["criteria"].as_object().unwrap();
        assert!(options.keys().eq(["save", "other", INSUFFICIENT]));
        let verdicts: Vec<Verdict> = completions
            .iter()
            .take(4)
            .map(|completion| match completion.outcome {
                Outcome::Answer(answer) => {
                    assert_eq!(answer.model.as_deref(), Some("m-2"));
                    answer.verdict
                }
                outcome => panic!("{outcome:?}"),
            })
            .collect();
        assert_eq!(
            verdicts,
            [
                Verdict::Choice("save".into()),
                Verdict::Bool(false),
                Verdict::Score(0.75),
                Verdict::Abstain
            ]
        );
    }

    #[test]
    fn only_declared_answers_count() {
        let choose = request(1, Ask::Choose, "a");
        let score = request(2, Ask::Score, "a");
        let decide = request(3, Ask::Decide, "a");
        for (request, answer) in [
            (&choose, json!({"choice": "delete_all", "confidence": 1.0})),
            (&choose, json!({"choice": "yes", "confidence": 1.0})),
            (&choose, json!({"choice": "save"})),
            (&choose, json!({"choice": "save", "confidence": 1.5})),
            (&decide, json!({"choice": "save", "confidence": 1.0})),
            (&score, json!({"score": 4.5, "confidence": 1.0})),
            (&score, json!({"score": null, "confidence": 1.0})),
            (&score, Json::Null),
        ] {
            let error = decode(request, &answer, &Json::Null).unwrap_err();
            assert!(matches!(error, ProviderError::Protocol(_)), "{answer}");
            assert!(!error.to_string().contains("delete_all"));
        }
    }

    #[test]
    fn a_refusal_ends_the_asking() {
        let reply = json!({"error": {"message": "out of credits"}}).to_string();
        // Only one reply: a second call would hang.
        let (url, requests) = server(vec![(402, reply)]);
        let (pool, completions) = start(&url, None);
        for id in 1..=2 {
            pool.submit(vec![request(id, Ask::Choose, &format!("title {id}"))])
                .unwrap();
            let outcome = completions.recv().unwrap().outcome;
            let refused = ProviderError::Refused("HTTP 402: out of credits".into());
            assert_eq!(outcome, Outcome::Failed(refused));
        }
        assert_eq!(requests.iter().count(), 1);
    }

    #[test]
    fn failures_keep_the_inputs_to_themselves() {
        let body = encode("m", &[request(1, Ask::Choose, "secret plans")]);
        let reply = json!({"error": {"message": "cannot parse \"secret plans\""}});
        let error = failure(400, Some(&reply), &body);
        assert!(matches!(error, ProviderError::Protocol(_)));
        assert!(!error.to_string().contains("secret"));
        assert_eq!(failure(429, None, &body), ProviderError::Overloaded);
        assert_eq!(failure(504, None, &body), ProviderError::Timeout);
        assert!(failure(500, None, &body).is_temporary());
        for status in [301, 401, 404, 451] {
            assert!(!failure(status, None, &body).is_temporary(), "{status}");
        }

        // Nobody listens there any more.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        drop(listener);
        let (pool, completions) = start(&url, None);
        pool.submit(vec![request(1, Ask::Choose, "a")]).unwrap();
        let outcome = completions.recv().unwrap().outcome;
        assert!(matches!(
            outcome,
            Outcome::Failed(ProviderError::Disconnected(_))
        ));
    }

    #[test]
    fn events_become_short_lines() {
        let line = EventLine {
            ago_ms: 40,
            kind: EventKind::Map,
            window: "other-1".into(),
            title: Some(Value::str("Updates")),
            app: None,
            size: Some((10, 20)),
        };
        assert_eq!(
            describe(&Content::Events(vec![line])),
            json!([{"ago_ms": 40, "event": "map", "window": "other-1", "title": "Updates", "size": "10x20"}])
        );
    }

    #[test]
    fn only_this_machine_is_local() {
        for url in [
            "http://127.0.0.1:8093/v1",
            "http://localhost/",
            "http://[::1]:80/x",
            "https://127.9.0.1",
        ] {
            assert!(is_loopback(url), "{url}");
        }
        for url in [
            "https://api.example.org/v1",
            "http://192.168.1.2:8093/",
            "http://127.0.0.1.example.org/",
            "http://localhost@example.org/",
            "http://localhost:80@example.org/",
            "ftp://localhost/",
            "localhost",
        ] {
            assert!(!is_loopback(url), "{url}");
        }
    }
}
