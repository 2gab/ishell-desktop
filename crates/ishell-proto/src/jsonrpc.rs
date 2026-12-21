// SPDX-FileCopyrightText: 2026 Gabriel da Silva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The JSON-RPC 2.0 envelope, one message per line.
//!
//! Batches are not supported: a line is one object.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::IshellError;

/// The `code` of an error. Those of JSON-RPC and of the protocol are negative;
/// those of ishell are the vim number (`E37` is 37), or [`ErrorCode::FAILED`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ErrorCode(pub i64);

impl ErrorCode {
    pub const PARSE_ERROR: Self = Self(-32700);
    pub const INVALID_REQUEST: Self = Self(-32600);
    pub const METHOD_NOT_FOUND: Self = Self(-32601);
    pub const INVALID_PARAMS: Self = Self(-32602);
    pub const INTERNAL_ERROR: Self = Self(-32603);

    /// Any method before `initialize`.
    pub const NOT_INITIALIZED: Self = Self(-32000);
    /// `data` is `{"supported": n}`.
    pub const UNSUPPORTED_PROTOCOL: Self = Self(-32001);
    /// A destructive command without `confirm: true`.
    pub const CONFIRMATION_REQUIRED: Self = Self(-32002);
    /// The queue changed since the `rev` that was sent. `data` is `{"rev": n}`.
    pub const STALE_REVISION: Self = Self(-32003);
    /// The effect or the topic was not granted to this client by `initialize`.
    pub const NOT_GRANTED: Self = Self(-32004);
    /// The command is run by the interface, not by the daemon.
    pub const INTERFACE_COMMAND: Self = Self(-32005);
    /// The command needs an explicit item, which a `:` line can't carry.
    pub const SELECTION_REQUIRED: Self = Self(-32006);
    /// The command exists only for compatibility with ishell-android.
    pub const NOT_ON_DESKTOP: Self = Self(-32007);
    /// The command is in the table, but this version of the daemon doesn't run it yet.
    pub const NOT_AVAILABLE: Self = Self(-32008);

    /// An ishell error with no vim number.
    pub const FAILED: Self = Self(1);
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorObject {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ErrorObject {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

impl From<IshellError> for ErrorObject {
    fn from(error: IshellError) -> Self {
        let code = error
            .number()
            .map_or(ErrorCode::FAILED, |number| ErrorCode(number.into()));
        Self::new(code, error.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Id {
    Number(i64),
    String(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: Id,
    pub method: String,
    pub params: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    /// `None` only when the id of the request couldn't be read.
    pub id: Option<Id>,
    pub outcome: Result<Value, ErrorObject>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request(Request),
    Notification(Notification),
    Response(Response),
}

/// A line that is not a valid message.
#[derive(Debug, Clone, PartialEq)]
pub struct Rejected {
    /// The id it had, when it could be read.
    pub id: Option<Id>,
    pub error: ErrorObject,
}

impl From<Rejected> for Response {
    fn from(rejected: Rejected) -> Self {
        Self {
            id: rejected.id,
            outcome: Err(rejected.error),
        }
    }
}

impl Message {
    /// Reads one line, with or without the line break.
    pub fn from_line(line: &str) -> Result<Self, Rejected> {
        let value: Value = serde_json::from_str(line).map_err(|error| Rejected {
            id: None,
            error: ErrorObject::new(ErrorCode::PARSE_ERROR, format!("Parse error: {error}")),
        })?;
        let Value::Object(mut fields) = value else {
            return Err(invalid(None, "a message is one JSON object"));
        };
        let id = match fields.remove("id") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(value) => match serde_json::from_value(value) {
                Ok(id) => Some(Some(id)),
                Err(_) => return Err(invalid(None, "id must be an integer or a string")),
            },
        };
        let known_id = id.clone().flatten();
        Self::from_fields(id, fields).map_err(|reason| invalid(known_id, reason))
    }

    /// `id` is `None` when absent and `Some(None)` when null.
    fn from_fields(
        id: Option<Option<Id>>,
        mut fields: Map<String, Value>,
    ) -> Result<Self, &'static str> {
        if fields.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Err("jsonrpc must be \"2.0\"");
        }
        let result = fields.remove("result");
        let error = fields.remove("error");
        if let Some(method) = fields.remove("method") {
            let Value::String(method) = method else {
                return Err("method must be a string");
            };
            if result.is_some() || error.is_some() {
                return Err("a message has either a method or an outcome");
            }
            let params = fields.remove("params");
            return match id {
                Some(Some(id)) => Ok(Self::Request(Request { id, method, params })),
                Some(None) => Err("the id of a request can't be null"),
                None => Ok(Self::Notification(Notification { method, params })),
            };
        }
        let outcome = match (result, error) {
            (Some(result), None) => Ok(result),
            (None, Some(error)) => {
                Err(serde_json::from_value(error).map_err(|_| "malformed error object")?)
            }
            (Some(_), Some(_)) => return Err("a response has either a result or an error"),
            (None, None) => return Err("missing method"),
        };
        let id = id.ok_or("a response needs an id")?;
        Ok(Self::Response(Response { id, outcome }))
    }

    /// One line of JSON, without the line break.
    pub fn to_line(&self) -> String {
        let mut line = Line {
            jsonrpc: "2.0",
            id: None,
            method: None,
            params: None,
            result: None,
            error: None,
        };
        match self {
            Self::Request(request) => {
                line.id = Some(Some(&request.id));
                line.method = Some(&request.method);
                line.params = request.params.as_ref();
            }
            Self::Notification(notification) => {
                line.method = Some(&notification.method);
                line.params = notification.params.as_ref();
            }
            Self::Response(response) => {
                line.id = Some(response.id.as_ref());
                match &response.outcome {
                    Ok(result) => line.result = Some(result),
                    Err(error) => line.error = Some(error),
                }
            }
        }
        serde_json::to_string(&line).expect("only string keys and finite numbers")
    }
}

/// The fields in the order they are easiest to read by hand.
#[derive(Serialize)]
struct Line<'a> {
    jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<Option<&'a Id>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    method: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a ErrorObject>,
}

fn invalid(id: Option<Id>, reason: &str) -> Rejected {
    let message = format!("Invalid Request: {reason}");
    Rejected {
        id,
        error: ErrorObject::new(ErrorCode::INVALID_REQUEST, message),
    }
}
