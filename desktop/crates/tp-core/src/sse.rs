use crate::error::CoreError;
use crate::global_chat::{
    GlobalChatStreamEvent, GlobalChatStreamReady, parse_global_done_value,
};
use crate::types::{
    ChatBtwStreamDone, ChatBtwStreamEvent, ChatBtwStreamReady, ChatStreamDone, ChatStreamEvent,
    ChatStreamReady, ChatStreamStatus, DashboardStreamEvent, DashboardStreamPayload,
    RunStreamDelta, RunStreamDoneEvent, RunStreamEvent, RunStreamLogEvent, RunStreamSnapshot,
    RunStreamStatusEvent, RunStreamToolEvent, SseFrame,
};
use bytes::Bytes;
use futures_util::Stream;
use futures_util::StreamExt;
use serde_json::Value;
use std::collections::VecDeque;
use std::pin::Pin;

#[derive(Debug, Default)]
pub struct SseParser {
    utf8_tail: Vec<u8>,
    buffer: String,
    first_line: bool,
    pending_cr: bool,
    event_type: String,
    data_lines: Vec<String>,
    last_event_id: Option<String>,
    retry: Option<u64>,
}

impl SseParser {
    pub fn new() -> Self {
        Self {
            first_line: true,
            ..Self::default()
        }
    }

    pub fn feed_bytes(&mut self, chunk: &[u8]) -> Vec<SseFrame> {
        if chunk.is_empty() {
            return Vec::new();
        }
        let mut combined = Vec::with_capacity(self.utf8_tail.len() + chunk.len());
        combined.extend_from_slice(&self.utf8_tail);
        combined.extend_from_slice(chunk);
        self.utf8_tail.clear();

        let mut text = String::new();
        let mut rest = combined.as_slice();
        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    text.push_str(valid);
                    break;
                }
                Err(err) => {
                    let valid_len = err.valid_up_to();
                    if valid_len > 0 {
                        // SAFETY: `valid_up_to` guarantees valid UTF-8 prefix.
                        text.push_str(std::str::from_utf8(&rest[..valid_len]).unwrap_or(""));
                    }
                    match err.error_len() {
                        None => {
                            self.utf8_tail.extend_from_slice(&rest[valid_len..]);
                            break;
                        }
                        Some(invalid_len) => {
                            text.push('\u{FFFD}');
                            rest = &rest[valid_len + invalid_len..];
                        }
                    }
                }
            }
        }

        if text.is_empty() {
            Vec::new()
        } else {
            self.feed_str(&text)
        }
    }

    pub fn feed_str(&mut self, input: &str) -> Vec<SseFrame> {
        if input.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut s = input;
        if self.pending_cr {
            self.pending_cr = false;
            if let Some(stripped) = s.strip_prefix('\n') {
                s = stripped;
            }
        }
        if s.ends_with('\r') {
            self.pending_cr = true;
        }
        let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
        self.buffer.push_str(&normalized);

        while let Some(idx) = self.buffer.find('\n') {
            let line = self.buffer[..idx].to_string();
            self.buffer.drain(..=idx);
            if let Some(frame) = self.process_line(&line) {
                out.push(frame);
            }
        }
        out
    }

    pub fn flush(&mut self) -> Vec<SseFrame> {
        let mut out = Vec::new();
        if !self.utf8_tail.is_empty() {
            let tail = std::mem::take(&mut self.utf8_tail);
            let lossy = String::from_utf8_lossy(&tail).into_owned();
            out.extend(self.feed_str(&lossy));
        }
        if !self.buffer.is_empty() {
            let line = std::mem::take(&mut self.buffer);
            if let Some(frame) = self.process_line(&line) {
                out.push(frame);
            }
        }
        if let Some(frame) = self.dispatch() {
            out.push(frame);
        }
        out
    }

    fn process_line(&mut self, raw_line: &str) -> Option<SseFrame> {
        let mut line = raw_line;
        if self.first_line {
            self.first_line = false;
            if let Some(stripped) = line.strip_prefix('\u{FEFF}') {
                line = stripped;
            }
        }
        if line.is_empty() {
            return self.dispatch();
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => {
                self.event_type = value.to_string();
            }
            "data" => {
                self.data_lines.push(value.to_string());
            }
            "id" => {
                if !value.contains('\0') {
                    self.last_event_id = Some(value.to_string());
                }
            }
            "retry" => {
                if !value.is_empty()
                    && value.bytes().all(|b| b.is_ascii_digit())
                    && let Ok(ms) = value.parse::<u64>()
                {
                    self.retry = Some(ms);
                }
            }
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<SseFrame> {
        if self.data_lines.is_empty() {
            self.event_type.clear();
            return None;
        }
        let data = self.data_lines.join("\n");
        self.data_lines.clear();
        let event = if self.event_type.is_empty() {
            "message".to_string()
        } else {
            std::mem::take(&mut self.event_type)
        };
        Some(SseFrame {
            event,
            data,
            id: self.last_event_id.clone(),
            retry: self.retry,
        })
    }
}

pub fn parse_dashboard_event(frame: &SseFrame) -> Result<DashboardStreamEvent, CoreError> {
    match frame.event.as_str() {
        "ready" => {
            let payload: DashboardStreamPayload = serde_json::from_str(&frame.data)?;
            Ok(DashboardStreamEvent::Ready {
                topics: payload.topics,
                version: payload.version,
            })
        }
        "update" => {
            let payload: DashboardStreamPayload = serde_json::from_str(&frame.data)?;
            Ok(DashboardStreamEvent::Update {
                topics: payload.topics,
                version: payload.version,
            })
        }
        _ => Ok(DashboardStreamEvent::Unknown {
            event: frame.event.clone(),
            data: frame.data.clone(),
        }),
    }
}

pub fn parse_chat_event(frame: &SseFrame) -> Result<ChatStreamEvent, CoreError> {
    match frame.event.as_str() {
        "ready" => Ok(ChatStreamEvent::Ready(serde_json::from_str::<
            ChatStreamReady,
        >(&frame.data)?)),
        "delta" => {
            let raw: Value = serde_json::from_str(&frame.data)?;
            let text = raw
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let turn = raw.get("turn").and_then(Value::as_i64);
            Ok(ChatStreamEvent::Delta { text, turn, raw })
        }
        "tool" => Ok(ChatStreamEvent::Tool(serde_json::from_str(&frame.data)?)),
        "status" => Ok(ChatStreamEvent::Status(serde_json::from_str::<
            ChatStreamStatus,
        >(&frame.data)?)),
        "log" => Ok(ChatStreamEvent::Log(serde_json::from_str(&frame.data)?)),
        "done" => Ok(ChatStreamEvent::Done(
            serde_json::from_str::<ChatStreamDone>(&frame.data)?,
        )),
        _ => Ok(ChatStreamEvent::Unknown {
            event: frame.event.clone(),
            data: frame.data.clone(),
        }),
    }
}

type ByteChunkStream = Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>;

pub struct SseStream {
    stream: ByteChunkStream,
    parser: SseParser,
    pending: VecDeque<SseFrame>,
    ended: bool,
}

impl SseStream {
    pub fn from_response(response: reqwest::Response) -> Self {
        Self {
            stream: Box::pin(response.bytes_stream()),
            parser: SseParser::new(),
            pending: VecDeque::new(),
            ended: false,
        }
    }

    pub async fn next_frame(&mut self) -> Option<Result<SseFrame, CoreError>> {
        loop {
            if let Some(frame) = self.pending.pop_front() {
                return Some(Ok(frame));
            }
            if self.ended {
                return None;
            }
            match self.stream.next().await {
                Some(Ok(bytes)) => {
                    for frame in self.parser.feed_bytes(&bytes) {
                        self.pending.push_back(frame);
                    }
                }
                Some(Err(err)) => {
                    self.ended = true;
                    return Some(Err(CoreError::Http(err)));
                }
                None => {
                    self.ended = true;
                    for frame in self.parser.flush() {
                        self.pending.push_back(frame);
                    }
                }
            }
        }
    }
}

pub struct DashboardStream {
    inner: SseStream,
}

impl DashboardStream {
    pub fn new(inner: SseStream) -> Self {
        Self { inner }
    }

    pub async fn next_event(&mut self) -> Option<Result<DashboardStreamEvent, CoreError>> {
        let frame = match self.inner.next_frame().await? {
            Ok(f) => f,
            Err(e) => return Some(Err(e)),
        };
        Some(parse_dashboard_event(&frame))
    }
}

pub fn parse_btw_event(frame: &SseFrame) -> Result<ChatBtwStreamEvent, CoreError> {
    match frame.event.as_str() {
        "ready" => Ok(ChatBtwStreamEvent::Ready(serde_json::from_str::<
            ChatBtwStreamReady,
        >(&frame.data)?)),
        "delta" => {
            let raw: Value = serde_json::from_str(&frame.data)?;
            let text = raw
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let turn = raw
                .get("turn")
                .and_then(Value::as_i64)
                .or_else(|| raw.get("message_id").and_then(Value::as_i64));
            Ok(ChatBtwStreamEvent::Delta { text, turn, raw })
        }
        "tool" => Ok(ChatBtwStreamEvent::Tool(serde_json::from_str(&frame.data)?)),
        "status" => Ok(ChatBtwStreamEvent::Status(serde_json::from_str::<
            ChatStreamStatus,
        >(&frame.data)?)),
        "log" => Ok(ChatBtwStreamEvent::Log(serde_json::from_str(&frame.data)?)),
        "done" => Ok(ChatBtwStreamEvent::Done(serde_json::from_str::<
            ChatBtwStreamDone,
        >(&frame.data)?)),
        _ => Ok(ChatBtwStreamEvent::Unknown {
            event: frame.event.clone(),
            data: frame.data.clone(),
        }),
    }
}

pub struct ChatBtwStream {
    inner: SseStream,
}

impl ChatBtwStream {
    pub fn new(inner: SseStream) -> Self {
        Self { inner }
    }

    pub async fn next_event(&mut self) -> Option<Result<ChatBtwStreamEvent, CoreError>> {
        let frame = match self.inner.next_frame().await? {
            Ok(f) => f,
            Err(e) => return Some(Err(e)),
        };
        Some(parse_btw_event(&frame))
    }
}

pub struct ChatStream {
    inner: SseStream,
}

impl ChatStream {
    pub fn new(inner: SseStream) -> Self {
        Self { inner }
    }

    pub async fn next_event(&mut self) -> Option<Result<ChatStreamEvent, CoreError>> {
        let frame = match self.inner.next_frame().await? {
            Ok(f) => f,
            Err(e) => return Some(Err(e)),
        };
        Some(parse_chat_event(&frame))
    }
}

pub fn parse_global_chat_event(frame: &SseFrame) -> Result<GlobalChatStreamEvent, CoreError> {
    match frame.event.as_str() {
        "ready" => Ok(GlobalChatStreamEvent::Ready(serde_json::from_str::<
            GlobalChatStreamReady,
        >(&frame.data)?)),
        "delta" => {
            let raw: Value = serde_json::from_str(&frame.data)?;
            let text = raw
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let turn = raw.get("turn").and_then(Value::as_i64);
            Ok(GlobalChatStreamEvent::Delta { text, turn, raw })
        }
        "tool" => Ok(GlobalChatStreamEvent::Tool(serde_json::from_str(
            &frame.data,
        )?)),
        "status" => Ok(GlobalChatStreamEvent::Status(serde_json::from_str::<
            ChatStreamStatus,
        >(&frame.data)?)),
        "log" => Ok(GlobalChatStreamEvent::Log(serde_json::from_str(
            &frame.data,
        )?)),
        "done" => {
            let raw: Value = serde_json::from_str(&frame.data)?;
            Ok(GlobalChatStreamEvent::Done(parse_global_done_value(raw)?))
        }
        _ => Ok(GlobalChatStreamEvent::Unknown {
            event: frame.event.clone(),
            data: frame.data.clone(),
        }),
    }
}

pub struct GlobalChatStream {
    inner: SseStream,
}

impl GlobalChatStream {
    pub fn new(inner: SseStream) -> Self {
        Self { inner }
    }

    pub async fn next_event(&mut self) -> Option<Result<GlobalChatStreamEvent, CoreError>> {
        let frame = match self.inner.next_frame().await? {
            Ok(f) => f,
            Err(e) => return Some(Err(e)),
        };
        Some(parse_global_chat_event(&frame))
    }
}

pub fn parse_run_stream_event(frame: &SseFrame) -> Result<RunStreamEvent, CoreError> {
    match frame.event.as_str() {
        "snapshot" => Ok(RunStreamEvent::Snapshot(serde_json::from_str::<
            RunStreamSnapshot,
        >(&frame.data)?)),
        "delta" => Ok(RunStreamEvent::Delta(serde_json::from_str::<
            RunStreamDelta,
        >(&frame.data)?)),
        "tool" => Ok(RunStreamEvent::Tool(serde_json::from_str::<
            RunStreamToolEvent,
        >(&frame.data)?)),
        "log" => Ok(RunStreamEvent::Log(serde_json::from_str::<
            RunStreamLogEvent,
        >(&frame.data)?)),
        "status" => Ok(RunStreamEvent::Status(serde_json::from_str::<
            RunStreamStatusEvent,
        >(&frame.data)?)),
        "done" => Ok(RunStreamEvent::Done(serde_json::from_str::<
            RunStreamDoneEvent,
        >(&frame.data)?)),
        _ => Ok(RunStreamEvent::Unknown {
            event: frame.event.clone(),
            data: frame.data.clone(),
        }),
    }
}

pub struct RunStream {
    inner: SseStream,
}

impl RunStream {
    pub fn new(inner: SseStream) -> Self {
        Self { inner }
    }

    pub async fn next_event(&mut self) -> Option<Result<RunStreamEvent, CoreError>> {
        let frame = match self.inner.next_frame().await? {
            Ok(f) => f,
            Err(e) => return Some(Err(e)),
        };
        Some(parse_run_stream_event(&frame))
    }
}
