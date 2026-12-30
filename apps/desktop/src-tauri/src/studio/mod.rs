//! Media modes, MCP, agents and automations (ADR 0075).
//!
//! Owns the media engines (speech, transcription, images, songs), automations,
//! the MCP client and server access, and agents, with their IPC commands. The
//! shell reaches it only through [`crate::ext::Extension`].

mod agents;
mod automations;
mod events;
mod mcp;
mod mcp_access;
mod media;
mod music;
mod voice;

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lokalsi_agents::service::AgentService;
use lokalsi_api_gateway::openai::ServerExtension;
use lokalsi_api_gateway::server::GatewayExtension;
use lokalsi_api_gateway_media::{MediaPhone, MediaServer};
use lokalsi_core::catalog::Modality;
use lokalsi_core::{hf, paths};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::service::{EngineService, EngineStatus};
use lokalsi_engines_media::automation::AutomationRunner;
use lokalsi_engines_media::media::MediaService;
use lokalsi_engines_media::media_modes::MediaModes;
use lokalsi_engines_media::python::{PyEnv, PythonEngine};
use lokalsi_hwprobe::HardwareProfile;
use lokalsi_mcp::manager::McpManager;
use tauri::ipc::Invoke;
use tauri::{AppHandle, Manager};

use crate::AppState;
use crate::ext::{BoxFut, ExtContext, Extension};

use self::events::StudioEvents;

/// The services of this part of the app.
pub struct StudioState {
    /// Speech, transcription, image and song jobs, on the app's job queue.
    pub media: Arc<MediaService>,
    /// The runner with the media modes (pipelines, phone, server).
    pub modes: Arc<MediaModes>,
    /// Automations as node graphs (ADR 0057).
    pub automations: Arc<AutomationRunner>,
    /// MCP servers and their tools (M2b).
    pub mcp: Arc<McpManager>,
    /// Open questions about new MCP clients (ADR 0034).
    pub consents: Arc<mcp_access::ConsentBroker>,
    /// Third-party agents: install, profiles, start (ADR 0026).
    pub agents: Arc<AgentService>,
}

/// These services from the app state.
pub trait StudioAccess {
    fn studio(&self) -> &StudioState;
}

fn studio_ext(state: &AppState) -> &StudioExt {
    state
        .ext
        .as_any()
        .downcast_ref::<StudioExt>()
        .expect("the app is built with StudioExt")
}

impl StudioAccess for AppState {
    fn studio(&self) -> &StudioState {
        &studio_ext(self).state
    }
}

/// Lists the IPC commands once, for the name check and the handler.
macro_rules! studio_commands {
    ($($module:ident :: $command:ident),* $(,)?) => {
        const COMMANDS: &[&str] = &[$(stringify!($command)),*];

        fn command_handler() -> Box<dyn Fn(Invoke) -> bool + Send + Sync + 'static> {
            Box::new(tauri::generate_handler![$($module::$command),*])
        }
    };
}

studio_commands!(
    mcp::mcp_list,
    mcp::mcp_save,
    mcp::mcp_delete,
    mcp::mcp_set_enabled,
    mcp::mcp_set_policy,
    mcp::mcp_reconnect,
    mcp::mcp_test,
    mcp::mcp_import,
    mcp::mcp_export,
    mcp::mcp_log,
    mcp::chat_tool_decision,
    media::transcribe,
    media::generate_image,
    media::export_transcript,
    media::export_image,
    media::export_jobs,
    media::reveal_job,
    media::image_metadata,
    voice::synthesize,
    voice::export_audio,
    music::compose_music,
    voice::list_voices,
    voice::inspect_sample,
    voice::save_recording,
    voice::sample_quality,
    voice::create_voice,
    voice::update_voice,
    voice::trim_voice,
    voice::duplicate_voice,
    voice::delete_voice,
    voice::export_voice,
    voice::import_voice,
    automations::automation_templates,
    automations::list_automations,
    automations::save_automation,
    automations::delete_automation,
    automations::run_automation,
    automations::cancel_automation_run,
    automations::list_automation_runs,
    automations::delete_automation_run,
    mcp_access::mcp_consents_pending,
    mcp_access::answer_mcp_consent,
    mcp_access::list_mcp_clients,
    mcp_access::revoke_mcp_client,
    mcp_access::mcp_setup,
    mcp_access::add_to_claude_code,
    agents::list_agents,
    agents::install_agent,
    agents::uninstall_agent,
    agents::start_agent,
);

pub fn build(ctx: &ExtContext) -> Arc<dyn Extension> {
    Arc::new(StudioExt {
        state: studio_state(ctx),
        handler: command_handler(),
    })
}

fn studio_state(ctx: &ExtContext) -> StudioState {
    let engine = |manifest: EngineManifest| {
        EngineService::new(
            manifest,
            ctx.db.clone(),
            hf::client(),
            lokalsi_core::library::platform_key(),
            ctx.data_root.join("engines"),
            &ctx.logs_dir,
            ctx.events.clone(),
        )
    };
    let tts = PythonEngine::new(
        ctx.db.clone(),
        hf::client(),
        lokalsi_core::library::platform_key(),
        ctx.data_root.join("engines"),
        &ctx.logs_dir,
        ctx.events.clone(),
    );
    tts.set_scheduler(Arc::clone(&ctx.scheduler));
    let media = MediaService::with_queue(
        Arc::clone(&ctx.queue),
        engine(EngineManifest::whisper_cpp()),
        engine(EngineManifest::sd_cpp()),
        tts,
    );
    let modes = MediaModes::new(Arc::clone(&ctx.modes), Arc::clone(&media));
    let studio_events = Arc::new(StudioEvents(ctx.events.clone()));
    if let Err(e) = lokalsi_automations::migrate(&ctx.db) {
        tracing::error!(error = %e, "cannot migrate the automation tables");
    }
    let automations =
        AutomationRunner::new(ctx.db.clone(), Arc::clone(&modes), studio_events.clone());
    let agents = AgentService::new(
        ctx.db.clone(),
        hf::client(),
        lokalsi_core::library::platform_key(),
        ctx.data_root.join("engines"),
        ctx.data_root.clone(),
        paths::logs_dir(&ctx.home),
        studio_events.clone(),
    );
    let mcp = McpManager::new(ctx.db.clone(), ctx.logs_dir.clone(), studio_events.clone());
    ctx.llm
        .set_tool_host(Arc::new(mcp::McpToolHost(Arc::clone(&mcp))));
    // Pictures in the chat (ADR 0071): the image mode with its default model.
    ctx.llm.set_image_maker(modes.clone());
    StudioState {
        media,
        modes,
        automations,
        mcp,
        consents: Arc::default(),
        agents,
    }
}

pub struct StudioExt {
    state: StudioState,
    handler: Box<dyn Fn(Invoke) -> bool + Send + Sync + 'static>,
}

impl StudioExt {
    /// The native engine `id` (whisper.cpp, stable-diffusion.cpp).
    fn native(&self, id: &str) -> Option<Arc<EngineService>> {
        let st = &self.state;
        [st.media.stt_engine(), st.media.image_engine()]
            .into_iter()
            .find(|e| e.manifest().id == id)
            .map(Arc::clone)
    }
}

impl Extension for StudioExt {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn handles(&self, command: &str) -> bool {
        COMMANDS.contains(&command)
    }

    fn invoke(&self, invoke: Invoke) -> bool {
        (self.handler)(invoke)
    }

    fn engine_statuses(&self, profile: Option<&HardwareProfile>) -> Vec<EngineStatus> {
        let st = &self.state;
        let media = &st.media;
        let mut list = vec![
            media.stt_engine().status(profile),
            media.image_engine().status(profile),
        ];
        list.extend(media.tts_engine().statuses());
        list
    }

    fn install_engine(
        &self,
        id: &str,
        build_id: Option<String>,
        engines_dir: PathBuf,
        profile: Option<HardwareProfile>,
        repair: bool,
    ) -> bool {
        let st = &self.state;
        if let Some(env) = PyEnv::from_engine(id) {
            let tts = Arc::clone(st.media.tts_engine());
            tts.set_engines_dir(engines_dir);
            tauri::async_runtime::spawn(async move {
                if let Err(e) = tts.install(env, repair).await {
                    tracing::warn!(engine = env.id(), error = %e, "environment install did not complete");
                }
            });
            return true;
        }
        let Some(service) = self.native(id) else {
            return false;
        };
        service.set_engines_dir(engines_dir);
        tauri::async_runtime::spawn(async move {
            if let Err(e) = service.install(build_id.as_deref(), profile.as_ref()).await {
                tracing::warn!(error = %e, "engine install did not complete");
            }
        });
        true
    }

    fn cancel_engine_install(&self, id: &str) -> bool {
        let st = &self.state;
        if let Some(env) = PyEnv::from_engine(id) {
            st.media.tts_engine().cancel_install(env);
            return true;
        }
        match self.native(id) {
            Some(service) => {
                service.cancel_install();
                true
            }
            None => false,
        }
    }

    fn uninstall_engine(&self, id: &str) -> Option<BoxFut<Result<(), String>>> {
        let st = &self.state;
        if let Some(env) = PyEnv::from_engine(id) {
            let tts = Arc::clone(st.media.tts_engine());
            return Some(Box::pin(async move {
                tts.uninstall(env).await.map_err(|e| e.to_string())
            }));
        }
        let service = self.native(id)?;
        Some(Box::pin(async move {
            service.uninstall().await.map_err(|e| e.to_string())
        }))
    }

    fn restart_engine(&self, id: &str) -> Option<BoxFut<Result<(), (String, String)>>> {
        let st = &self.state;
        if let Some(env) = PyEnv::from_engine(id) {
            // The worker starts again with the next job.
            let tts = Arc::clone(st.media.tts_engine());
            return Some(Box::pin(async move {
                tts.stop_worker(env).await;
                Ok(())
            }));
        }
        let service = self.native(id)?;
        Some(Box::pin(async move {
            service
                .restart()
                .await
                .map_err(|(code, detail)| (code.to_string(), detail))
        }))
    }

    fn engine_log_path(&self, id: &str) -> Option<PathBuf> {
        let st = &self.state;
        if PyEnv::from_engine(id).is_some() {
            return Some(st.media.tts_engine().log_path().to_path_buf());
        }
        self.native(id).map(|s| s.status(None).log_path)
    }

    fn ensure_engine_for(&self, app: &AppHandle, modality: Modality) {
        let st = &self.state;
        let state = app.state::<AppState>();
        let service: Arc<EngineService> = match modality {
            Modality::Stt => Arc::clone(st.media.stt_engine()),
            Modality::Image => Arc::clone(st.media.image_engine()),
            Modality::Tts | Modality::Music => return voice::ensure_tts_engines(app),
            Modality::Llm | Modality::Decision => return,
        };
        if service.installed().ok().flatten().is_some() {
            return;
        }
        if service.status(state.hardware().as_ref()).builds.is_empty() {
            tracing::info!(engine = %service.manifest().id, "no build for this computer, not installing");
            return;
        }
        service.set_engines_dir(crate::chat::engines_dir(&state));
        tauri::async_runtime::spawn(async move {
            if let Err(e) = service.ensure_installed().await {
                tracing::warn!(error = %e, "automatic engine installation failed");
            }
        });
    }

    fn on_hardware(&self, profile: Option<HardwareProfile>) {
        let st = &self.state;
        let media = &st.media;
        media.stt_engine().set_profile(profile.clone());
        media.image_engine().set_profile(profile.clone());
        st.agents.set_hardware(profile.clone());
        media.tts_engine().set_profile(profile);
    }

    fn on_data_dir(&self, app: &AppHandle, dir: &Path) {
        let st = &self.state;
        let engines = dir.join("engines");
        let media = &st.media;
        media.stt_engine().set_engines_dir(engines.clone());
        media.image_engine().set_engines_dir(engines.clone());
        media.tts_engine().set_engines_dir(engines.clone());
        media.set_data_dir(dir.to_path_buf());
        st.agents.set_dirs(engines, dir.to_path_buf());
        media::allow_outputs(app);
    }

    fn setup(&self, app: &AppHandle) {
        let st = &self.state;
        st.mcp
            .set_resolver(Arc::new(mcp::BuiltinResolver(app.clone())));
        // Enabled tool servers start now (installing built-ins if needed), so
        // their card shows "connected" or the error, not "off" under a switch
        // that is on.
        let manager = Arc::clone(&st.mcp);
        tauri::async_runtime::spawn(async move { manager.connect_enabled().await });
        media::allow_outputs(app);
        let state = app.state::<AppState>();
        for modality in [
            Modality::Stt,
            Modality::Image,
            Modality::Tts,
            Modality::Music,
        ] {
            if crate::resolve::has_model(&state, modality) {
                self.ensure_engine_for(app, modality);
            }
        }
        let tts = Arc::clone(st.media.tts_engine());
        tauri::async_runtime::spawn(async move { tts.refresh_sizes().await });
    }

    fn exit(&self) {
        let st = &self.state;
        tauri::async_runtime::block_on(st.media.tts_engine().stop_all());
        tauri::async_runtime::block_on(st.mcp.disconnect_all());
        // Agents' background helpers (Cline's hub); agent windows stay open.
        st.agents.stop_background();
    }

    fn server_extension(&self, app: &AppHandle) -> Option<Arc<dyn ServerExtension>> {
        let st = &self.state;
        let state = app.state::<AppState>();
        let resolver =
            Arc::clone(&state.resolver) as Arc<dyn lokalsi_engines::modes::ModelResolver>;
        let server = MediaServer::with_consent(
            Arc::clone(&st.modes),
            resolver,
            Arc::clone(&st.automations),
            Arc::new(mcp_access::TauriConsent {
                app: app.clone(),
                broker: Arc::clone(&st.consents),
            }),
        );
        Some(server.extension())
    }

    fn gateway_extension(&self, app: &AppHandle) -> Option<Arc<dyn GatewayExtension>> {
        let st = &self.state;
        let state = app.state::<AppState>();
        let resolver =
            Arc::clone(&state.resolver) as Arc<dyn lokalsi_engines::modes::ModelResolver>;
        // The phone may use the MCP tools of this computer (ADR 0051).
        let tools: Arc<dyn lokalsi_engines::tools::ToolHost> =
            Arc::new(mcp::McpToolHost(Arc::clone(&st.mcp)));
        Some(MediaPhone::new(Arc::clone(&st.modes), resolver).extension_with_tools(tools))
    }
}
