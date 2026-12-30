//! M5 acceptance for the local API (PRD §15 item 12): pairing with matching
//! codes works, a mismatched code aborts, and nothing passes without pairing.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use std::collections::HashMap;

use lokalsi_api_gateway::api::{
    DecisionAnswer, DecisionJobRequest, DecisionKind, DecisionProbability, DecisionQuestion,
    GalleryItem, ImageRequest, JobFile, JobView, ModelOption, MusicJobRequest, SpeechRequest,
    Transcription, Turn, Voice,
};
use lokalsi_api_gateway::client::{self, ClientError, Connection};
use lokalsi_api_gateway::keys::{KeyStore, MemoryKeyStore};
use lokalsi_api_gateway::pairing::{DeviceIdentity, QrPayload};
use lokalsi_api_gateway::server::{
    ApiError, Backend, BoxFut, Gateway, GatewayConfig, GatewayEvents, GatewayExtension, NoEvents,
    PairingState, PairingView,
};
use lokalsi_api_gateway::tls;
use lokalsi_api_gateway_media::media_routes::{MediaBackend, MediaExtension};
use lokalsi_core::db::Db;
use tokio::sync::mpsc;

struct Fake {
    dir: PathBuf,
    /// Job id → (device that started it, its state).
    jobs: Mutex<HashMap<i64, (String, JobView)>>,
}

impl Backend for Fake {
    fn modes(&self) -> Vec<String> {
        vec!["chat".into()]
    }
    fn models(&self, mode: &str) -> Vec<ModelOption> {
        match mode {
            "chat" => vec![
                ModelOption {
                    id: "small:q4".into(),
                    name: "Small Q4".into(),
                    default: true,
                    vision: false,
                },
                ModelOption {
                    id: "big:q8".into(),
                    name: "Big Q8".into(),
                    default: false,
                    vision: false,
                },
            ],
            _ => Vec::new(),
        }
    }
    fn chat(
        &self,
        messages: Vec<Turn>,
        model: Option<String>,
    ) -> BoxFut<'_, Result<(String, String), ApiError>> {
        Box::pin(async move {
            let last = messages
                .last()
                .map(|m| m.content.clone())
                .unwrap_or_default();
            Ok((
                format!("echo: {last}"),
                model.unwrap_or_else(|| "fake".into()),
            ))
        })
    }
    fn start_decision(&self, device: &str, r: DecisionJobRequest) -> Result<JobView, ApiError> {
        self.record(device, |view| {
            view.kind = "decision".into();
            view.answers = r
                .questions
                .iter()
                .map(|q| DecisionAnswer {
                    id: q.id.clone(),
                    label: "yes".into(),
                    probabilities: vec![
                        DecisionProbability {
                            label: "yes".into(),
                            p: 0.75,
                        },
                        DecisionProbability {
                            label: "no".into(),
                            p: 0.25,
                        },
                    ],
                    confidence: 0.5,
                    score: None,
                })
                .collect();
            Ok(())
        })
    }
    fn job(&self, device: &str, job_id: i64) -> Option<JobView> {
        let jobs = self.jobs.lock().unwrap();
        jobs.get(&job_id)
            .filter(|(owner, _)| owner == device)
            .map(|(_, v)| v.clone())
    }
    fn cancel_job(&self, device: &str, job_id: i64) -> bool {
        let mut jobs = self.jobs.lock().unwrap();
        match jobs.get_mut(&job_id) {
            Some((owner, v)) if owner == device && !v.finished() => {
                v.status = "cancelled".into();
                true
            }
            _ => false,
        }
    }
}

impl Fake {
    /// Stores a new job of `device`; `build` fills in what the request makes of it.
    fn record(
        &self,
        device: &str,
        build: impl FnOnce(&mut JobView) -> Result<(), ApiError>,
    ) -> Result<JobView, ApiError> {
        let mut jobs = self.jobs.lock().unwrap();
        let job_id = 100 + jobs.len() as i64;
        let mut view = JobView {
            job_id,
            kind: String::new(),
            status: "done".into(),
            progress: Some(1.0),
            error: None,
            model: "fake".into(),
            files: Vec::new(),
            answers: Vec::new(),
        };
        build(&mut view)?;
        jobs.insert(job_id, (device.to_owned(), view.clone()));
        Ok(view)
    }
}

impl MediaBackend for Fake {
    fn modes(&self) -> Vec<String> {
        vec!["stt".into()]
    }
    fn models(&self, _mode: &str) -> Option<Vec<ModelOption>> {
        None
    }
    fn transcribe(
        &self,
        audio: PathBuf,
        language: Option<String>,
        model: Option<String>,
    ) -> BoxFut<'_, Result<Transcription, ApiError>> {
        Box::pin(async move {
            let n = std::fs::read(&audio).unwrap().len();
            let with = model.map(|m| format!(" with {m}")).unwrap_or_default();
            Ok(Transcription {
                text: format!("{n} bytes{with}"),
                language,
                segments: vec![],
                job_id: Some(1),
            })
        })
    }
    fn speak(&self, _req: SpeechRequest) -> BoxFut<'_, Result<PathBuf, ApiError>> {
        Box::pin(async { Err(ApiError::new(409, "no_media_model", "")) })
    }
    fn image(&self, _req: ImageRequest) -> BoxFut<'_, Result<Vec<PathBuf>, ApiError>> {
        Box::pin(async { Err(ApiError::new(409, "no_media_model", "")) })
    }
    /// Images finish at once; a song with the style "long" keeps running until it is cancelled.
    fn start_image(&self, device: &str, r: ImageRequest) -> Result<JobView, ApiError> {
        self.record(device, |view| {
            if r.prompt.trim().is_empty() {
                return Err(ApiError::new(400, "empty", ""));
            }
            view.kind = "image".into();
            view.files.push(JobFile {
                index: 0,
                content_type: "image/png".into(),
            });
            Ok(())
        })
    }
    fn start_music(&self, device: &str, r: MusicJobRequest) -> Result<JobView, ApiError> {
        self.record(device, |view| {
            view.kind = "music".into();
            if r.caption == "long" {
                view.status = "running".into();
                view.progress = Some(0.3);
            } else {
                view.files.push(JobFile {
                    index: 0,
                    content_type: "audio/mpeg".into(),
                });
            }
            Ok(())
        })
    }
    /// Speech finishes at once with a WAV; the request's settings are not checked here.
    fn start_speech(&self, device: &str, r: SpeechRequest) -> Result<JobView, ApiError> {
        self.record(device, |view| {
            if r.input.trim().is_empty() {
                return Err(ApiError::new(400, "empty", ""));
            }
            view.kind = "tts".into();
            view.files.push(JobFile {
                index: 0,
                content_type: "audio/wav".into(),
            });
            Ok(())
        })
    }
    fn voices(&self) -> Vec<Voice> {
        Vec::new()
    }
    fn gallery(&self, _limit: u32) -> Vec<GalleryItem> {
        vec![GalleryItem {
            job_id: 7,
            kind: "image".into(),
            text: "kot".into(),
            model: "fake".into(),
            created_at: 0,
            files: 1,
            params: serde_json::json!({ "prompt": "kot", "seed": 42 }),
        }]
    }
    /// Only the gallery's image 7 exists.
    fn delete_gallery_item(&self, job_id: i64) -> Result<bool, ApiError> {
        Ok(job_id == 7)
    }
    fn gallery_file(&self, job_id: i64, index: usize) -> Option<PathBuf> {
        match (job_id, index) {
            (7, 0) => Some(self.dir.join("image.png")),
            (8, 0) => Some(self.dir.join("speech.wav")),
            _ => None,
        }
    }
    fn upload_dir(&self) -> PathBuf {
        self.dir.clone()
    }
    fn thumb_dir(&self) -> PathBuf {
        self.dir.join("thumbs")
    }
}

/// The media phone routes on top of the fake.
fn extension(fake: &Arc<Fake>) -> Arc<dyn GatewayExtension> {
    let media: Arc<dyn MediaBackend> = fake.clone();
    Arc::new(MediaExtension(media))
}

struct Events {
    tx: Mutex<mpsc::UnboundedSender<PairingView>>,
}

impl GatewayEvents for Events {
    fn pairing_changed(&self, view: &PairingView) {
        let _ = self.tx.lock().unwrap().send(view.clone());
    }
}

fn config() -> GatewayConfig {
    GatewayConfig {
        bind: "127.0.0.1".parse().unwrap(),
        port: 0,
        advertise_host: "127.0.0.1".into(),
        computer_name: "Test PC".into(),
        version: "0.1.0".into(),
    }
}

struct Setup {
    gateway: Gateway,
    events: mpsc::UnboundedReceiver<PairingView>,
    keys: Arc<MemoryKeyStore>,
    _dir: tempfile::TempDir,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("app.db")).unwrap());
    // Results the fake gallery serves: one image, one speech file.
    let results = dir.path().join("uploads");
    std::fs::create_dir_all(&results).unwrap();
    image::RgbImage::from_pixel(800, 600, image::Rgb([200, 120, 40]))
        .save(results.join("image.png"))
        .unwrap();
    std::fs::write(results.join("speech.wav"), b"RIFF....WAVE").unwrap();
    let keys = Arc::new(MemoryKeyStore::default());
    let (cert, key) = tls::generate().unwrap();
    let (tx, events) = mpsc::unbounded_channel();
    let fake = Arc::new(Fake {
        dir: dir.path().join("uploads"),
        jobs: Mutex::default(),
    });
    let gateway = Gateway::start(
        config(),
        cert,
        key,
        db,
        keys.clone(),
        fake.clone(),
        Some(extension(&fake)),
        Arc::new(Events { tx: Mutex::new(tx) }),
    )
    .await
    .unwrap();
    Setup {
        gateway,
        events,
        keys,
        _dir: dir,
    }
}

async fn next_state(
    events: &mut mpsc::UnboundedReceiver<PairingView>,
    state: PairingState,
) -> PairingView {
    loop {
        let v = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("pairing event")
            .unwrap();
        if v.state == state {
            return v;
        }
    }
}

fn spawn_pair(
    payload: &QrPayload,
    phone: &DeviceIdentity,
    name: &'static str,
) -> tokio::task::JoinHandle<Result<client::Credentials, ClientError>> {
    let payload = payload.clone();
    let seed = *phone.seed();
    tokio::spawn(
        async move { client::pair(&payload, &DeviceIdentity::from_seed(seed), name).await },
    )
}

#[tokio::test]
async fn pairing_with_matching_codes_gives_a_working_key() {
    let mut s = setup().await;
    let view = s.gateway.begin_pairing();
    assert_eq!(view.state, PairingState::Waiting);
    assert!(view.qr.as_ref().is_some_and(|q| q.size >= 21));
    let payload = QrPayload::parse(&view.uri).unwrap();
    assert_eq!(payload.fingerprint, s.gateway.fingerprint());
    assert_eq!(payload.name, "Test PC");

    let phone = DeviceIdentity::generate();
    let phone_code = client::code_for(&payload, &phone);
    let pairing = spawn_pair(&payload, &phone, "Pixel 9");
    let confirm = next_state(&mut s.events, PairingState::Confirm).await;
    assert_eq!(
        confirm.code.as_deref(),
        Some(phone_code.as_str()),
        "both screens show the same code"
    );
    assert_eq!(confirm.device_name.as_deref(), Some("Pixel 9"));
    assert!(s.gateway.confirm_pairing(true));
    let creds = pairing.await.unwrap().unwrap();
    next_state(&mut s.events, PairingState::Paired).await;
    assert_eq!(creds.computer_name, "Test PC");
    assert_eq!(
        s.keys.device_key(&creds.device_id).as_deref(),
        Some(creds.access_key.as_str()),
        "the access key lives in the credential store"
    );
    assert_eq!(s.gateway.devices().len(), 1);

    let conn = Connection::from_credentials(&creds).unwrap();
    let info = conn.info().await.unwrap();
    assert_eq!(info.modes, ["chat", "stt"]);
    let answer = conn
        .chat(
            vec![Turn {
                role: "user".into(),
                content: "cześć".into(),
                ..Turn::default()
            }],
            None,
        )
        .await
        .unwrap();
    assert_eq!(answer, "echo: cześć");
    let t = conn
        .transcribe(vec![1, 2, 3], "m4a", Some("pl"), None)
        .await
        .unwrap();
    assert_eq!(t.text, "3 bytes");
    let err = conn
        .speak(&SpeechRequest {
            input: "x".into(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), "no_media_model");

    // The token is one-time: a second phone cannot reuse the QR code.
    let again = client::pair(&payload, &DeviceIdentity::generate(), "Intruz")
        .await
        .unwrap_err();
    assert_eq!(again.code(), "pairing_expired");

    // "Odłącz" revokes the key at once.
    assert!(s.gateway.unpair(&creds.device_id).unwrap());
    assert_eq!(conn.info().await.unwrap_err().code(), "unauthorized");
    assert!(s.keys.device_key(&creds.device_id).is_none());
    s.gateway.stop().await;
}

#[tokio::test]
async fn mismatched_code_aborts_the_pairing() {
    let mut s = setup().await;
    let payload = QrPayload::parse(&s.gateway.begin_pairing().uri).unwrap();
    // The phone the user holds…
    let phone = DeviceIdentity::generate();
    let phone_code = client::code_for(&payload, &phone);
    // …but an attacker who saw the QR code answers first with his own key.
    let attacker = DeviceIdentity::generate();
    let attempt = spawn_pair(&payload, &attacker, "Pixel 9");
    let confirm = next_state(&mut s.events, PairingState::Confirm).await;
    assert_ne!(
        confirm.code.as_deref(),
        Some(phone_code.as_str()),
        "the computer shows a code different from the user's phone"
    );
    // The user sees different codes and presses "Nie zgadza się".
    assert!(s.gateway.confirm_pairing(false));
    let err = attempt.await.unwrap().unwrap_err();
    assert_eq!(err.code(), "pairing_rejected");
    next_state(&mut s.events, PairingState::Rejected).await;
    assert!(s.gateway.devices().is_empty());
    assert!(s.gateway.pairing().is_none());
    // The real phone cannot continue with the same token either.
    let late = client::pair(&payload, &phone, "Pixel 9").await.unwrap_err();
    assert_eq!(late.code(), "pairing_expired");
    s.gateway.stop().await;
}

#[tokio::test]
async fn unpaired_and_foreign_requests_are_rejected() {
    let s = setup().await;
    let port = s.gateway.addr().port();
    let fp = s.gateway.fingerprint();
    let anon = Connection::unauthenticated("127.0.0.1", port, fp);
    for path in [
        "/v1/info",
        "/v1/voices",
        "/v1/gallery",
        "/v1/gallery/1/files/0",
        "/v1/gallery/7/files/0/thumb",
        "/v1/models?mode=chat",
        "/v1/jobs/100",
    ] {
        let err = anon
            .send("GET", path, None, vec![], Duration::from_secs(5))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, ClientError::Api { status: 401, code, .. } if code == "unauthorized"),
            "{path}: {err:?}"
        );
    }
    for path in [
        "/v1/chat/completions",
        "/v1/audio/transcriptions",
        "/v1/audio/speech",
        "/v1/images/generations",
        "/v1/jobs/image",
        "/v1/jobs/music",
        "/v1/jobs/decision",
        "/v1/jobs/100/cancel",
    ] {
        let err = anon
            .send(
                "POST",
                path,
                Some("application/json"),
                b"{}".to_vec(),
                Duration::from_secs(5),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code(), "unauthorized", "{path}");
    }
    // A made-up key.
    let forged = anon
        .clone()
        .with_authorization(Some("Bearer abcd.efgh".into()));
    assert_eq!(forged.info().await.unwrap_err().code(), "unauthorized");
    // Requests from web pages (Origin header) are refused before anything else.
    let err = anon
        .send_with(
            "GET",
            "/v1/info",
            None,
            &[("origin", "http://evil.example")],
            vec![],
            Duration::from_secs(5),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "forbidden_origin");
    // Pairing without a QR code shown on the computer.
    let payload = QrPayload {
        host: "127.0.0.1".into(),
        port,
        fingerprint: fp,
        token: "guess".into(),
        name: String::new(),
    };
    let err = client::pair(&payload, &DeviceIdentity::generate(), "x")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "pairing_expired");
    // A different certificate (someone else answering on that address) fails TLS.
    let wrong_pin = Connection::unauthenticated("127.0.0.1", port, [0u8; 32]);
    assert!(matches!(
        wrong_pin.info().await.unwrap_err(),
        ClientError::Tls(_)
    ));
    s.gateway.stop().await;
}

#[tokio::test]
async fn guessing_the_token_cancels_the_pairing() {
    let mut s = setup().await;
    let mut payload = QrPayload::parse(&s.gateway.begin_pairing().uri).unwrap();
    payload.token = "wrong".into();
    for _ in 0..5 {
        let err = client::pair(&payload, &DeviceIdentity::generate(), "x")
            .await
            .unwrap_err();
        assert_eq!(err.code(), "bad_token");
    }
    next_state(&mut s.events, PairingState::Cancelled).await;
    assert!(s.gateway.pairing().is_none());
    s.gateway.stop().await;
}

#[tokio::test]
async fn keys_and_certificate_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Db::open(&dir.path().join("app.db")).unwrap());
    let keys = Arc::new(MemoryKeyStore::default());
    let cert_path = dir.path().join("gateway").join("cert.der");
    let (cert, key) =
        lokalsi_api_gateway::keys::load_or_create_identity(&cert_path, keys.as_ref()).unwrap();
    let (cert2, _) =
        lokalsi_api_gateway::keys::load_or_create_identity(&cert_path, keys.as_ref()).unwrap();
    assert_eq!(cert, cert2, "the pinned certificate stays the same");
    let fake = || {
        Arc::new(Fake {
            dir: dir.path().to_path_buf(),
            jobs: Mutex::default(),
        })
    };
    let fake1 = fake();
    let (tx, mut events) = mpsc::unbounded_channel();
    let g = Gateway::start(
        config(),
        cert.clone(),
        key.clone(),
        db.clone(),
        keys.clone(),
        fake1.clone(),
        Some(extension(&fake1)),
        Arc::new(Events { tx: Mutex::new(tx) }),
    )
    .await
    .unwrap();
    let payload = QrPayload::parse(&g.begin_pairing().uri).unwrap();
    let task = spawn_pair(&payload, &DeviceIdentity::generate(), "P");
    next_state(&mut events, PairingState::Confirm).await;
    g.confirm_pairing(true);
    let mut creds = task.await.unwrap().unwrap();
    g.stop().await;

    let fake2 = fake();
    let g2 = Gateway::start(
        config(),
        cert,
        key,
        db,
        keys,
        fake2.clone(),
        Some(extension(&fake2)),
        Arc::new(NoEvents),
    )
    .await
    .unwrap();
    creds.port = g2.addr().port();
    let info = Connection::from_credentials(&creds)
        .unwrap()
        .info()
        .await
        .unwrap();
    assert_eq!(info.computer_name, "Test PC");
    g2.stop().await;
}

#[tokio::test]
async fn phone_picks_models_and_gets_private_thumbnails() {
    let mut s = setup().await;
    let payload = QrPayload::parse(&s.gateway.begin_pairing().uri).unwrap();
    let phone = DeviceIdentity::generate();
    let pairing = spawn_pair(&payload, &phone, "Pixel 8a");
    next_state(&mut s.events, PairingState::Confirm).await;
    assert!(s.gateway.confirm_pairing(true));
    let creds = pairing.await.unwrap().unwrap();
    let conn = Connection::from_credentials(&creds).unwrap();

    // Model pickers: the installed models of a mode, with the default marked.
    let models = conn.models("chat").await.unwrap();
    assert_eq!(models.len(), 2);
    assert!(models[0].default && !models[1].default);
    assert!(conn.models("stt").await.unwrap().is_empty());
    let bad = conn.models("rm -rf").await.unwrap_err();
    assert_eq!(bad.code(), "bad_request");

    // The chosen model reaches the backend.
    let reply = conn
        .send(
            "POST",
            "/v1/chat/completions",
            Some("application/json"),
            serde_json::to_vec(&serde_json::json!({
                "messages": [{"role": "user", "content": "hej"}],
                "model": "big:q8"
            }))
            .unwrap(),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(body["model"], "big:q8");
    let t = conn
        .transcribe(vec![1, 2], "wav", None, Some("whisper:q5_0"))
        .await
        .unwrap();
    assert_eq!(t.text, "2 bytes with whisper:q5_0");

    // Thumbnails: a small JPEG, never cached, only for images.
    let thumb = conn.gallery_thumb(7, 0).await.unwrap();
    assert_eq!(thumb.content_type, "image/jpeg");
    assert_eq!(thumb.cache_control, "no-store");
    let img = image::load_from_memory(&thumb.body).unwrap();
    assert!(
        img.width() <= 384 && img.height() <= 384,
        "{}x{}",
        img.width(),
        img.height()
    );
    assert!(thumb.body.len() < 60_000, "{} bytes", thumb.body.len());
    let full = conn.gallery_file(7, 0).await.unwrap();
    assert_eq!(full.content_type, "image/png");
    assert_eq!(full.cache_control, "no-store");
    assert_eq!(
        conn.gallery_thumb(8, 0).await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(
        conn.gallery_thumb(99, 0).await.unwrap_err().code(),
        "not_found"
    );

    // After "Odłącz" the same phone gets nothing, thumbnails included.
    assert!(s.gateway.unpair(&creds.device_id).unwrap());
    assert_eq!(
        conn.gallery_thumb(7, 0).await.unwrap_err().code(),
        "unauthorized"
    );
    s.gateway.stop().await;
}

async fn pair_phone(s: &mut Setup, name: &'static str) -> Connection {
    let payload = QrPayload::parse(&s.gateway.begin_pairing().uri).unwrap();
    let pairing = spawn_pair(&payload, &DeviceIdentity::generate(), name);
    next_state(&mut s.events, PairingState::Confirm).await;
    assert!(s.gateway.confirm_pairing(true));
    let creds = pairing.await.unwrap().unwrap();
    next_state(&mut s.events, PairingState::Paired).await;
    Connection::from_credentials(&creds).unwrap()
}

/// ADR 0027: the phone starts images, songs and decisions as jobs, polls
/// them and downloads the result; other phones cannot see or cancel them.
#[tokio::test]
async fn phone_runs_image_music_and_decision_jobs() {
    let mut s = setup().await;
    let phone = pair_phone(&mut s, "Pixel 8a").await;
    let other = pair_phone(&mut s, "Pixel 9").await;

    // Image: started, polled, the file downloaded (never cached).
    let started = phone
        .start_image(&ImageRequest {
            prompt: "kot w kapeluszu".into(),
            aspect: Some("3:4".into()),
            negative_prompt: "rozmazane".into(),
            count: Some(2),
            seed: Some(42),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(started.kind, "image");
    let polled = phone.job(started.job_id).await.unwrap();
    assert!(polled.finished());
    assert_eq!(polled.files[0].content_type, "image/png");
    let reply = phone
        .send(
            "GET",
            &format!("/v1/jobs/{}", started.job_id),
            None,
            vec![],
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert_eq!(reply.cache_control, "no-store");
    let empty = phone
        .start_image(&ImageRequest {
            prompt: " ".into(),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(empty.code(), "empty");

    // Song: an MP3 to play.
    let song = phone
        .start_music(&MusicJobRequest {
            caption: "spokojny jazz".into(),
            duration: Some(60.0),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(song.kind, "music");
    assert_eq!(song.files[0].content_type, "audio/mpeg");

    // Speech as a job (ADR 0037): a WAV, the same as `/v1/audio/speech`.
    let speech = phone
        .start_speech(&SpeechRequest {
            input: "Dzień dobry".into(),
            speed: Some(1.2),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(speech.kind, "tts");
    assert_eq!(speech.files[0].content_type, "audio/wav");

    // Gallery: the settings come along for "use again"; a result can be deleted once.
    let items = phone.gallery(10).await.unwrap();
    assert_eq!(items[0].params["seed"], 42);
    phone.delete_gallery_item(7).await.unwrap();
    assert_eq!(
        phone.delete_gallery_item(99).await.unwrap_err().code(),
        "not_found"
    );

    // Decision: every answer with its probabilities.
    let decision = phone
        .start_decision(&DecisionJobRequest {
            state: "Kup tanie zegarki!".into(),
            questions: vec![DecisionQuestion {
                id: "spam".into(),
                instructions: "Czy to spam?".into(),
                kind: DecisionKind::YesNo,
            }],
            model: None,
        })
        .await
        .unwrap();
    let a = &phone.job(decision.job_id).await.unwrap().answers[0];
    assert_eq!((a.id.as_str(), a.label.as_str()), ("spam", "yes"));
    let sum: f64 = a.probabilities.iter().map(|p| p.p).sum();
    assert!((sum - 1.0).abs() < 1e-9);
    // A question in the wrong shape is refused before it reaches the backend.
    let bad = phone
        .send(
            "POST",
            "/v1/jobs/decision",
            Some("application/json"),
            br#"{"state":"x","questions":[{"id":"q","instructions":"?","type":"maybe"}]}"#.to_vec(),
            Duration::from_secs(5),
        )
        .await
        .unwrap_err();
    assert_eq!(bad.code(), "bad_request");

    // A long song: another phone neither sees nor cancels it; its owner can.
    let long = phone
        .start_music(&MusicJobRequest {
            caption: "long".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(long.status, "running");
    assert_eq!(
        other.job(long.job_id).await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(
        other.cancel_job(long.job_id).await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(phone.job(long.job_id).await.unwrap().status, "running");
    let cancelled = phone.cancel_job(long.job_id).await.unwrap();
    assert_eq!(cancelled.status, "cancelled");
    s.gateway.stop().await;
}
