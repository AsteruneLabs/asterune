use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(crate) enum Dialog<A> {
    Waiting(Box<dyn FnMut() -> Result<Option<A>, TryRecvError>>),
    Answered(Option<A>),
}

pub(crate) enum Answer<A> {
    Waiting,
    Chosen(A),
    Cancelled,
}

impl<A> Dialog<A> {
    pub(crate) fn poll(&mut self) -> Answer<A> {
        let answer = match self {
            Self::Answered(answer) => answer.take(),
            Self::Waiting(arrived) => match arrived() {
                Ok(answer) => answer,
                Err(TryRecvError::Empty) => return Answer::Waiting,
                Err(TryRecvError::Disconnected) => None,
            },
        };
        match answer {
            Some(answer) => Answer::Chosen(answer),
            None => Answer::Cancelled,
        }
    }

    fn from(answer: Receiver<Option<A>>) -> Self
    where
        A: 'static,
    {
        Self::Waiting(Box::new(move || answer.try_recv()))
    }

    pub(crate) fn map<B: 'static>(self, with: fn(A) -> B) -> Dialog<B>
    where
        A: 'static,
    {
        match self {
            Self::Answered(answer) => Dialog::Answered(answer.map(with)),
            Self::Waiting(mut arrived) => {
                Dialog::Waiting(Box::new(move || Ok(arrived()?.map(with))))
            }
        }
    }
}

pub(crate) struct FileDialog {
    title: String,
    #[cfg_attr(
        target_family = "wasm",
        expect(dead_code, reason = "a browser starts where it likes")
    )]
    start: Option<PathBuf>,
    filters: Vec<(String, Vec<String>)>,
    file_name: Option<String>,
}

pub(crate) fn titled(title: impl Into<String>, start: Option<&Path>) -> FileDialog {
    FileDialog {
        title: title.into(),
        start: start.map(Path::to_path_buf),
        filters: Vec::new(),
        file_name: None,
    }
}

impl FileDialog {
    pub(crate) fn add_filter(
        mut self,
        label: impl Into<String>,
        extensions: &[impl ToString],
    ) -> Self {
        let extensions = extensions.iter().map(ToString::to_string).collect();
        self.filters.push((label.into(), extensions));
        self
    }

    pub(crate) fn set_file_name(mut self, name: impl Into<String>) -> Self {
        self.file_name = Some(name.into());
        self
    }
}

#[cfg(not(target_family = "wasm"))]
impl FileDialog {
    pub(crate) fn pick_file(self) -> Dialog<PathBuf> {
        self.ask(rfd::FileDialog::pick_file)
    }

    pub(crate) fn pick_files(self) -> Dialog<Vec<PathBuf>> {
        self.ask(rfd::FileDialog::pick_files)
    }

    pub(crate) fn pick_folder(self) -> Dialog<PathBuf> {
        self.ask(rfd::FileDialog::pick_folder)
    }

    pub(crate) fn save_file(self) -> Dialog<PathBuf> {
        self.ask(rfd::FileDialog::save_file)
    }

    fn ask<A: Send + 'static>(self, show: fn(rfd::FileDialog) -> Option<A>) -> Dialog<A> {
        let ask = move || show(self.system());
        if cfg!(target_os = "macos") {
            return Dialog::Answered(asterune_telemetry::waiting(ask));
        }
        let (sender, receiver) = mpsc::channel();
        let _ = asterune_platform::thread::Builder::new()
            .name("studio-file-dialog".to_owned())
            .spawn(move || {
                let _ = sender.send(ask());
            });
        Dialog::from(receiver)
    }

    fn system(self) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new().set_title(self.title);
        let start = self.start.as_deref().and_then(|start| {
            [Some(start), start.parent()]
                .into_iter()
                .flatten()
                .find(|folder| asterune_platform::fs::is_dir(folder))
        });
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        for (label, extensions) in &self.filters {
            dialog = dialog.add_filter(label, extensions);
        }
        match self.file_name {
            Some(name) => dialog.set_file_name(name),
            None => dialog,
        }
    }
}

#[cfg(target_family = "wasm")]
impl FileDialog {
    pub(crate) fn pick_file(self) -> Dialog<PathBuf> {
        self.ask(Pick::File, |chosen| chosen.into_iter().next())
    }

    pub(crate) fn pick_files(self) -> Dialog<Vec<PathBuf>> {
        self.ask(Pick::Files, |chosen| (!chosen.is_empty()).then_some(chosen))
    }

    pub(crate) fn pick_folder(self) -> Dialog<PathBuf> {
        self.ask(Pick::Folder, |chosen| chosen.into_iter().next())
    }

    pub(crate) fn save_file(self) -> Dialog<PathBuf> {
        let folder = Path::new(files::DOWNLOADS);
        let _ = asterune_platform::fs::create_dir_all(folder);
        let name = self.file_name.unwrap_or(self.title);
        Dialog::Answered(Some(folder.join(name)))
    }

    fn ask<A: 'static>(self, pick: Pick, answer: fn(Vec<PathBuf>) -> Option<A>) -> Dialog<A> {
        let extensions = self.filters.into_iter().next();
        let extensions = extensions.map_or_else(Vec::new, |(_, extensions)| extensions);
        let (sender, receiver) = mpsc::channel();
        files::choose(pick, &extensions, move |chosen| {
            let chosen = chosen.unwrap_or_else(|error| {
                tracing::warn!("No files were chosen: {error}");
                Vec::new()
            });
            let _ = sender.send(answer(chosen));
        });
        Dialog::from(receiver)
    }
}

#[cfg(target_family = "wasm")]
use asterune_engine::web::files::{self, Pick};
