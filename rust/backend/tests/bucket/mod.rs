//! An S3 store in memory, as strict as the real one about what the server relies on:
//! a key is never overwritten, and a listing knows every object.
#![allow(dead_code)]
use aulora_backend::{HttpClient, Outbound, Reply, Request, Sending, Settings, Unreachable};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
};

const ROOT: &str = "http://bucket.test/aulora";

/// What happens to the next request of this method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nothing is done, and nobody answers.
    Down,
    /// It is done, and the answer is lost.
    Lost,
    /// The store refuses.
    Refused,
}

#[derive(Default)]
pub struct Bucket {
    objects: Mutex<BTreeMap<String, Vec<u8>>>,
    faults: Mutex<VecDeque<(&'static str, Fault)>>,
    /// Methods and keys, in order.
    seen: Mutex<Vec<(String, String)>>,
}

impl Bucket {
    /// Settings that make this the server's storage, and its only network.
    pub fn install(self: &Arc<Self>, settings: &mut Settings) {
        settings.outbound = Outbound::new(self.clone());
        self.configure(settings);
    }

    pub fn configure(&self, settings: &mut Settings) {
        for (name, value) in [
            ("S3_ENDPOINT_URL", "http://bucket.test"),
            ("S3_ACCESS_KEY", "fixture"),
            ("S3_SECRET_KEY", "fixture-secret"),
        ] {
            settings.env = settings.env.with(name, value);
        }
    }

    pub fn keys(&self) -> Vec<String> {
        self.objects.lock().unwrap().keys().cloned().collect()
    }
    pub fn object(&self, key: &str) -> Option<Vec<u8>> {
        self.objects.lock().unwrap().get(key).cloned()
    }
    pub fn change(&self, key: &str, bytes: Vec<u8>) {
        self.objects.lock().unwrap().insert(key.into(), bytes);
    }
    /// Something outside the server deletes it.
    pub fn lose(&self, key: &str) {
        self.objects.lock().unwrap().remove(key);
    }
    pub fn fault(&self, method: &'static str, fault: Fault) {
        self.faults.lock().unwrap().push_back((method, fault));
    }
    pub fn count(&self, method: &str) -> usize {
        let seen = self.seen.lock().unwrap();
        seen.iter().filter(|(m, _)| m == method).count()
    }

    pub fn serves(url: &str) -> bool {
        url.starts_with(ROOT)
    }

    fn listing(&self, query: &str) -> Vec<u8> {
        let prefix = url::form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == "prefix")
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
             <IsTruncated>false</IsTruncated>",
        );
        for (key, bytes) in self.objects.lock().unwrap().iter() {
            if key.starts_with(&prefix) {
                xml.push_str(&format!(
                    "<Contents><Key>{key}</Key><Size>{}</Size></Contents>",
                    bytes.len()
                ));
            }
        }
        xml.push_str("</ListBucketResult>");
        xml.into_bytes()
    }

    fn carry_out(&self, request: Request, key: &str, query: &str) -> (u16, Vec<u8>) {
        let mut objects = self.objects.lock().unwrap();
        match request.method.as_str() {
            "PUT" => {
                assert!(
                    request
                        .headers
                        .iter()
                        .any(|(k, v)| *k == "if-none-match" && v == "*"),
                    "an upload that could overwrite"
                );
                if objects.contains_key(key) {
                    return (412, Vec::new());
                }
                objects.insert(key.into(), request.body);
                (200, Vec::new())
            }
            "DELETE" => {
                objects.remove(key);
                (204, Vec::new())
            }
            _ if key.is_empty() => {
                drop(objects);
                (200, self.listing(query))
            }
            _ => match objects.get(key) {
                Some(bytes) => ranged(&request, bytes),
                None => (404, Vec::new()),
            },
        }
    }

    pub fn answer(&self, request: Request) -> Result<Reply, Unreachable> {
        let rest = request.url.strip_prefix(ROOT).ok_or(Unreachable)?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        assert!(query.contains("X-Amz-Signature="), "an unsigned request");
        let (key, query) = (path.trim_start_matches('/').to_owned(), query.to_owned());
        let method = request.method.to_string();
        self.seen
            .lock()
            .unwrap()
            .push((method.clone(), key.clone()));
        let fault = {
            let mut faults = self.faults.lock().unwrap();
            let at = faults.iter().position(|(m, _)| *m == method);
            at.and_then(|at| faults.remove(at)).map(|(_, fault)| fault)
        };
        let (status, body) = match fault {
            Some(Fault::Down) => return Err(Unreachable),
            Some(Fault::Refused) => (503, Vec::new()),
            fault => {
                let done = self.carry_out(request, &key, &query);
                if fault == Some(Fault::Lost) {
                    return Err(Unreachable);
                }
                done
            }
        };
        Ok(Reply {
            status,
            location: None,
            body,
        })
    }
}

/// The start of an object, up to the last byte that was asked for.
fn ranged(request: &Request, bytes: &[u8]) -> (u16, Vec<u8>) {
    let range = request.headers.iter().find(|(name, _)| *name == "range");
    let range = range.and_then(|(_, value)| {
        let (from, last) = value.strip_prefix("bytes=")?.split_once('-')?;
        Some((from.parse::<usize>().ok()?, last.parse::<usize>().ok()?))
    });
    match range {
        None => (200, bytes.to_vec()),
        Some((from, _)) if from >= bytes.len() => (416, Vec::new()),
        Some((from, last)) => {
            let end = bytes.len().min(last.saturating_add(1));
            (206, bytes[from..end].to_vec())
        }
    }
}

impl HttpClient for Bucket {
    fn send(&self, request: Request) -> Sending<'_> {
        Box::pin(async move { self.answer(request) })
    }
}
