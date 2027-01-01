use asterune_game_core::providers::system::{
    HardwareInfo, Pick, PickRequest, Picked, PowerInfo, ProcessOutput, ProcessRequest,
    SystemProvider, run_local,
};

use super::{clipboard, files, window};

pub struct PageSystem {
    game: String,
}

impl PageSystem {
    pub fn new(game: impl Into<String>) -> Self {
        Self { game: game.into() }
    }
}

fn time_zone() -> Option<String> {
    let options = js_sys::Intl::DateTimeFormat::default().resolved_options();
    js_sys::Reflect::get(&options, &"timeZone".into())
        .ok()?
        .as_string()
}

fn show(title: &str, body: &str) -> Result<(), String> {
    let options = web_sys::NotificationOptions::new();
    options.set_body(body);
    web_sys::Notification::new_with_options(title, &options)
        .map(|_| ())
        .map_err(|error| format!("the browser cannot notify: {error:?}"))
}

impl SystemProvider for PageSystem {
    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        clipboard::set_text(text);
        Ok(())
    }

    fn clipboard(&self) -> Result<String, String> {
        Ok(clipboard::text())
    }

    fn open_url(&self, url: &str) -> Result<bool, String> {
        let question = format!(
            "{} wants to open this link:\n\n{url}\n\nOpen it?",
            self.game
        );
        if !window().confirm_with_message(&question).unwrap_or(false) {
            return Ok(false);
        }
        super::open_link(url).map(|()| true)
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        use web_sys::NotificationPermission::{Denied, Granted};
        if !js_sys::Reflect::has(&window(), &"Notification".into()).unwrap_or(false) {
            return Err("this browser has no notifications".into());
        }
        match web_sys::Notification::permission() {
            Granted => return show(title, body),
            Denied => return Err("notifications are blocked for this page".into()),
            _ => {
                let asking = web_sys::Notification::request_permission()
                    .map_err(|error| format!("the browser cannot notify: {error:?}"))?;
                let (title, body) = (title.to_owned(), body.to_owned());
                wasm_bindgen_futures::spawn_local(async move {
                    let _ = wasm_bindgen_futures::JsFuture::from(asking).await;
                    if web_sys::Notification::permission() == Granted
                        && let Err(error) = show(&title, &body)
                    {
                        tracing::warn!("{error}");
                    }
                });
            }
        }
        Ok(())
    }

    fn hardware(&self) -> HardwareInfo {
        let navigator = window().navigator();
        HardwareInfo {
            cpu: String::new(),
            cores: navigator.hardware_concurrency() as u32,
            memory: None,
            gpu: None,
            gpu_backend: None,
            video_memory: None,
            architecture: std::env::consts::ARCH.to_owned(),
            os_version: navigator.user_agent().unwrap_or_default(),
        }
    }

    fn power(&self) -> Option<PowerInfo> {
        None
    }

    fn locale(&self) -> String {
        window()
            .navigator()
            .language()
            .unwrap_or_else(|| "en-US".to_owned())
    }

    fn time_zone(&self) -> String {
        time_zone().unwrap_or_else(|| "UTC".to_owned())
    }

    fn pick(&self, what: Pick, request: &PickRequest, answer: Picked) {
        let kind = match what {
            Pick::Open if request.multiple => files::Pick::Files,
            Pick::Open => files::Pick::File,
            Pick::Folder => files::Pick::Folder,
            Pick::Save => {
                let place = files::place(request.name.as_deref().unwrap_or("download"));
                return answer(
                    place
                        .map(|path| vec![path])
                        .map_err(|error| error.to_string()),
                );
            }
        };
        let any = request
            .filters
            .iter()
            .any(|filter| filter.extensions.is_empty());
        let extensions: Vec<String> = match any {
            true => Vec::new(),
            false => request
                .filters
                .iter()
                .flat_map(|filter| filter.extensions.clone())
                .collect(),
        };
        files::choose(kind, &extensions, answer);
    }

    fn run(&self, request: &ProcessRequest) -> Result<ProcessOutput, String> {
        run_local(request)
    }
}
