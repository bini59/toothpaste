use crate::capabilities::{EvaluateCapabilitiesOptions, evaluate_server_capabilities};
use crate::client::TpClient;
use crate::error::CoreError;
use crate::inbox::{MultiInboxProfileInput, is_profile_subscribable};
use crate::profile::ApiClientConfig;
use crate::types::{DashboardState, DashboardStreamEvent, ServerMetaProbe};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub enum ActiveProfileStreamEvent {
    Switched {
        generation: u64,
        profile_id: Option<String>,
    },
    MetaUpdated {
        generation: u64,
        profile_id: String,
        probe: ServerMetaProbe,
    },
    StateUpdated {
        generation: u64,
        profile_id: String,
        state: Box<DashboardState>,
    },
    StreamConnected {
        generation: u64,
        profile_id: String,
        connected: bool,
    },
    TopicsUpdated {
        generation: u64,
        profile_id: String,
        topics: Vec<String>,
        version: u64,
    },
    Unauthorized {
        generation: u64,
        profile_id: String,
        message: String,
    },
    Offline {
        generation: u64,
        profile_id: String,
        message: String,
    },
}

impl ActiveProfileStreamEvent {
    pub fn generation(&self) -> u64 {
        match self {
            Self::Switched { generation, .. }
            | Self::MetaUpdated { generation, .. }
            | Self::StateUpdated { generation, .. }
            | Self::StreamConnected { generation, .. }
            | Self::TopicsUpdated { generation, .. }
            | Self::Unauthorized { generation, .. }
            | Self::Offline { generation, .. } => *generation,
        }
    }
}

pub struct ActiveProfileSession {
    http: reqwest::Client,
    generation: Arc<AtomicU64>,
    worker: Mutex<Option<JoinHandle<()>>>,
    tx: broadcast::Sender<ActiveProfileStreamEvent>,
}

impl ActiveProfileSession {
    pub fn new() -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self::with_http_client(http))
    }

    pub fn with_http_client(http: reqwest::Client) -> Self {
        let (tx, _) = broadcast::channel(128);
        Self {
            http,
            generation: Arc::new(AtomicU64::new(0)),
            worker: Mutex::new(None),
            tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ActiveProfileStreamEvent> {
        self.tx.subscribe()
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn is_current_generation(&self, generation: u64) -> bool {
        self.current_generation() == generation
    }

    pub fn invalidate(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Abort the previous active SSE/polling worker and start an isolated worker for `input`.
    pub async fn switch_profile(&self, input: Option<MultiInboxProfileInput>) -> u64 {
        self.stop_worker().await;
        let gen_num = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let profile_id = input.as_ref().map(|i| i.profile.id.clone());
        let _ = self.tx.send(ActiveProfileStreamEvent::Switched {
            generation: gen_num,
            profile_id,
        });

        let Some(input) = input else {
            return gen_num;
        };

        if !is_profile_subscribable(&input.profile, input.has_token()) {
            let _ = self.tx.send(ActiveProfileStreamEvent::Unauthorized {
                generation: gen_num,
                profile_id: input.profile.id,
                message: "로그인 필요".to_string(),
            });
            return gen_num;
        }

        let http = self.http.clone();
        let generation = self.generation.clone();
        let tx = self.tx.clone();
        let handle = tokio::spawn(async move {
            run_active_session_worker(input, http, generation, gen_num, tx).await;
        });
        let mut guard = self.worker.lock().await;
        if self.generation.load(Ordering::Acquire) == gen_num {
            *guard = Some(handle);
        } else {
            handle.abort();
        }
        gen_num
    }

    async fn stop_worker(&self) {
        let mut guard = self.worker.lock().await;
        if let Some(handle) = guard.take() {
            handle.abort();
        }
    }

    pub async fn shutdown(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.stop_worker().await;
    }
}

impl Drop for ActiveProfileSession {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut guard) = self.worker.try_lock()
            && let Some(handle) = guard.take()
        {
            handle.abort();
        }
    }
}

async fn run_active_session_worker(
    input: MultiInboxProfileInput,
    http: reqwest::Client,
    generation: Arc<AtomicU64>,
    my_gen: u64,
    tx: broadcast::Sender<ActiveProfileStreamEvent>,
) {
    let is_alive = || generation.load(Ordering::Acquire) == my_gen;
    let id = input.profile.id.clone();

    let Ok(client) = TpClient::with_http_client(
        ApiClientConfig::new(input.profile.url.clone(), input.token.clone()),
        http,
    ) else {
        if is_alive() {
            let _ = tx.send(ActiveProfileStreamEvent::Offline {
                generation: my_gen,
                profile_id: id,
                message: "잘못된 서버 URL".to_string(),
            });
        }
        return;
    };

    let mut effective_meta = input.profile.meta.clone();
    let mut effective_legacy = input.profile.meta_legacy;
    let mut backoff = Duration::from_secs(2);

    loop {
        if !is_alive() {
            return;
        }

        if let Ok(probe) = client.fetch_meta().await {
            if !is_alive() {
                return;
            }
            match &probe {
                ServerMetaProbe::Ok(meta) => {
                    effective_meta = Some(meta.clone());
                    effective_legacy = false;
                }
                ServerMetaProbe::Legacy => {
                    effective_meta = None;
                    effective_legacy = true;
                }
            }
            let _ = tx.send(ActiveProfileStreamEvent::MetaUpdated {
                generation: my_gen,
                profile_id: id.clone(),
                probe,
            });
        }

        let caps = evaluate_server_capabilities(
            effective_meta.as_ref(),
            &EvaluateCapabilitiesOptions {
                is_remote: !input.profile.is_loopback(),
                meta_legacy: effective_legacy,
                ..EvaluateCapabilitiesOptions::default()
            },
        );
        let supports_sse = caps.supports_fetch_sse;

        match client.fetch_state().await {
            Ok(state) => {
                if !is_alive() {
                    return;
                }
                let _ = tx.send(ActiveProfileStreamEvent::StateUpdated {
                    generation: my_gen,
                    profile_id: id.clone(),
                    state: Box::new(state),
                });
            }
            Err(CoreError::Unauthorized { .. }) => {
                if is_alive() {
                    let msg = if input.has_token() {
                        "인증 만료"
                    } else {
                        "로그인 필요"
                    };
                    let _ = tx.send(ActiveProfileStreamEvent::Unauthorized {
                        generation: my_gen,
                        profile_id: id,
                        message: msg.to_string(),
                    });
                }
                return;
            }
            Err(err) => {
                if is_alive() {
                    let _ = tx.send(ActiveProfileStreamEvent::Offline {
                        generation: my_gen,
                        profile_id: id.clone(),
                        message: err.to_string(),
                    });
                }
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(60));
                continue;
            }
        }

        if !supports_sse {
            tokio::time::sleep(Duration::from_secs(15)).await;
            continue;
        }

        match client.connect_dashboard_stream().await {
            Ok(mut stream) => {
                if !is_alive() {
                    return;
                }
                backoff = Duration::from_secs(2);
                let _ = tx.send(ActiveProfileStreamEvent::StreamConnected {
                    generation: my_gen,
                    profile_id: id.clone(),
                    connected: true,
                });

                while let Some(item) = stream.next_event().await {
                    if !is_alive() {
                        return;
                    }
                    match item {
                        Ok(DashboardStreamEvent::Ready { .. }) => {}
                        Ok(DashboardStreamEvent::Update { topics, version }) => {
                            let _ = tx.send(ActiveProfileStreamEvent::TopicsUpdated {
                                generation: my_gen,
                                profile_id: id.clone(),
                                topics,
                                version,
                            });
                            match client.fetch_state().await {
                                Ok(state) if is_alive() => {
                                    let _ = tx.send(ActiveProfileStreamEvent::StateUpdated {
                                        generation: my_gen,
                                        profile_id: id.clone(),
                                        state: Box::new(state),
                                    });
                                }
                                Err(CoreError::Unauthorized { .. }) => {
                                    if is_alive() {
                                        let _ =
                                            tx.send(ActiveProfileStreamEvent::StreamConnected {
                                                generation: my_gen,
                                                profile_id: id.clone(),
                                                connected: false,
                                            });
                                        let _ = tx.send(ActiveProfileStreamEvent::Unauthorized {
                                            generation: my_gen,
                                            profile_id: id,
                                            message: if input.has_token() {
                                                "인증 만료"
                                            } else {
                                                "로그인 필요"
                                            }
                                            .to_string(),
                                        });
                                    }
                                    return;
                                }
                                _ => {}
                            }
                        }
                        Ok(DashboardStreamEvent::Unknown { .. }) => {}
                        Err(CoreError::Unauthorized { .. }) => {
                            if is_alive() {
                                let _ = tx.send(ActiveProfileStreamEvent::StreamConnected {
                                    generation: my_gen,
                                    profile_id: id.clone(),
                                    connected: false,
                                });
                                let _ = tx.send(ActiveProfileStreamEvent::Unauthorized {
                                    generation: my_gen,
                                    profile_id: id,
                                    message: if input.has_token() {
                                        "인증 만료"
                                    } else {
                                        "로그인 필요"
                                    }
                                    .to_string(),
                                });
                            }
                            return;
                        }
                        Err(_) => break,
                    }
                }

                if is_alive() {
                    let _ = tx.send(ActiveProfileStreamEvent::StreamConnected {
                        generation: my_gen,
                        profile_id: id.clone(),
                        connected: false,
                    });
                }
            }
            Err(CoreError::Unauthorized { .. }) => {
                if is_alive() {
                    let _ = tx.send(ActiveProfileStreamEvent::Unauthorized {
                        generation: my_gen,
                        profile_id: id,
                        message: if input.has_token() {
                            "인증 만료"
                        } else {
                            "로그인 필요"
                        }
                        .to_string(),
                    });
                }
                return;
            }
            Err(_) => {
                if is_alive() {
                    let _ = tx.send(ActiveProfileStreamEvent::StreamConnected {
                        generation: my_gen,
                        profile_id: id.clone(),
                        connected: false,
                    });
                }
            }
        }

        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}
