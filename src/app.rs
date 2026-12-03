use crate::compression::{self, CancellationToken, CompressionError, CompressionResult, Preset};
use crate::files;
use iced::{Subscription, Task, Theme};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Running,
    Cancelling,
}

#[derive(Default)]
pub(crate) struct App {
    pub(crate) input: Option<PathBuf>,
    pub(crate) input_size: Option<u64>,
    pub(crate) output_directory: Option<PathBuf>,
    pub(crate) preset: Preset,
    pub(crate) phase: Phase,
    pub(crate) progress: f32,
    pub(crate) progress_direction: f32,
    pub(crate) drag_hovered: bool,
    pub(crate) status: String,
    pub(crate) result: Option<CompressionResult>,
    pub(crate) cancellation: Option<CancellationToken>,
    pub(crate) started_at: Option<Instant>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    ChooseFile,
    FileChosen(Option<PathBuf>),
    ChooseOutputFolder,
    OutputFolderChosen(Option<PathBuf>),
    ResetOutputFolder,
    FileDropped(PathBuf),
    DragHover(bool),
    PresetChanged(Preset),
    Compress,
    CancelCompression,
    CompressAnother,
    OpenOutputFolder,
    OpenCompressedFile,
    ProgressTick,
    CompressionFinished(Result<CompressionResult, CompressionError>),
}

pub(crate) fn theme(_: &App) -> Theme {
    Theme::Dark
}

pub(crate) fn subscription(app: &App) -> Subscription<Message> {
    let progress = if matches!(app.phase, Phase::Running | Phase::Cancelling) {
        Subscription::run(progress_stream)
    } else {
        Subscription::none()
    };
    Subscription::batch([progress, iced::event::listen_with(file_event_message)])
}

fn progress_stream() -> impl iced::futures::Stream<Item = Message> {
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(35));
            if sender.unbounded_send(Message::ProgressTick).is_err() {
                break;
            }
        }
    });
    receiver
}

fn file_event_message(
    event: iced::Event,
    _: iced::event::Status,
    _: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Window(iced::window::Event::FileDropped(path)) => {
            Some(Message::FileDropped(path))
        }
        iced::Event::Window(iced::window::Event::FileHovered(_)) => Some(Message::DragHover(true)),
        iced::Event::Window(iced::window::Event::FilesHoveredLeft) => {
            Some(Message::DragHover(false))
        }
        _ => None,
    }
}

pub(crate) fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::ChooseFile if app.phase == Phase::Idle => Task::perform(
            async {
                rfd::AsyncFileDialog::new()
                    .add_filter("PDF document", &["pdf"])
                    .pick_file()
                    .await
                    .map(|f| f.path().to_path_buf())
            },
            Message::FileChosen,
        ),
        Message::ChooseFile => Task::none(),
        Message::FileChosen(Some(path)) => {
            choose_pdf(app, path);
            Task::none()
        }
        Message::FileChosen(None) => Task::none(),
        Message::FileDropped(path) if app.phase == Phase::Idle => {
            app.drag_hovered = false;
            choose_pdf(app, path);
            Task::none()
        }
        Message::FileDropped(_) => Task::none(),
        Message::DragHover(value) if app.phase == Phase::Idle => {
            app.drag_hovered = value;
            Task::none()
        }
        Message::DragHover(_) => Task::none(),
        Message::ChooseOutputFolder if app.phase == Phase::Idle && app.input.is_some() => {
            Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|f| f.path().to_path_buf())
                },
                Message::OutputFolderChosen,
            )
        }
        Message::ChooseOutputFolder => Task::none(),
        Message::OutputFolderChosen(Some(path)) => {
            if path.is_dir() {
                app.output_directory = Some(path);
                app.status.clear();
            } else {
                app.status = "Choose an existing destination folder.".into();
            }
            Task::none()
        }
        Message::OutputFolderChosen(None) => Task::none(),
        Message::ResetOutputFolder => {
            app.output_directory = None;
            app.status.clear();
            Task::none()
        }
        Message::PresetChanged(preset) if app.phase == Phase::Idle => {
            app.preset = preset;
            Task::none()
        }
        Message::PresetChanged(_) => Task::none(),
        Message::Compress if app.phase == Phase::Idle => {
            let Some(input) = app.input.clone() else {
                app.status = "Choose a PDF file first.".into();
                return Task::none();
            };
            let destination = app
                .output_directory
                .clone()
                .or_else(|| input.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."));
            let preset = app.preset;
            let token = CancellationToken::default();
            app.cancellation = Some(token.clone());
            app.phase = Phase::Running;
            app.progress = 0.0;
            app.progress_direction = 1.0;
            app.started_at = Some(Instant::now());
            app.status = "Compressing… this may take a moment.".into();
            app.result = None;
            Task::perform(
                run_compression(input, destination, preset, token),
                Message::CompressionFinished,
            )
        }
        Message::Compress => Task::none(),
        Message::CancelCompression if app.phase == Phase::Running => {
            if let Some(token) = &app.cancellation {
                token.cancel();
            }
            app.phase = Phase::Cancelling;
            app.status = "Stopping Ghostscript and cleaning temporary output…".into();
            Task::none()
        }
        Message::CancelCompression => Task::none(),
        Message::CompressAnother if app.phase == Phase::Idle => {
            app.input = None;
            app.input_size = None;
            app.output_directory = None;
            app.result = None;
            app.status.clear();
            Task::none()
        }
        Message::CompressAnother => Task::none(),
        Message::OpenOutputFolder if app.phase == Phase::Idle => {
            if let Some(result) = &app.result {
                if let Some(folder) = result.output.parent() {
                    if let Err(e) = files::open_folder(folder) {
                        app.status = e;
                    }
                }
            }
            Task::none()
        }
        Message::OpenOutputFolder => Task::none(),
        Message::OpenCompressedFile if app.phase == Phase::Idle => {
            if let Some(result) = &app.result {
                if let Err(e) = files::open_file(&result.output) {
                    app.status = e;
                }
            }
            Task::none()
        }
        Message::OpenCompressedFile => Task::none(),
        Message::ProgressTick if matches!(app.phase, Phase::Running | Phase::Cancelling) => {
            app.progress += app.progress_direction * 2.5;
            if app.progress >= 100.0 {
                app.progress = 100.0;
                app.progress_direction = -1.0;
            } else if app.progress <= 0.0 {
                app.progress = 0.0;
                app.progress_direction = 1.0;
            }
            Task::none()
        }
        Message::ProgressTick => Task::none(),
        Message::CompressionFinished(result) => {
            app.phase = Phase::Idle;
            app.cancellation = None;
            app.started_at = None;
            app.progress = 0.0;
            app.drag_hovered = false;
            match result {
                Ok(result) => {
                    app.status.clear();
                    app.result = Some(result);
                }
                Err(error) => {
                    app.result = None;
                    app.status = error.message();
                }
            }
            Task::none()
        }
    }
}

fn choose_pdf(app: &mut App, path: PathBuf) {
    match files::validate_input(&path).and_then(|()| {
        std::fs::metadata(&path)
            .map(|m| m.len())
            .map_err(|e| format!("Could not read the PDF size: {e}"))
    }) {
        Ok(size) => {
            app.input = Some(path);
            app.input_size = Some(size);
            app.output_directory = None;
            app.result = None;
            app.status.clear();
            app.drag_hovered = false;
        }
        Err(error) => app.status = error,
    }
}

async fn run_compression(
    input: PathBuf,
    destination: PathBuf,
    preset: Preset,
    token: CancellationToken,
) -> Result<CompressionResult, CompressionError> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(compression::compress_pdf(
            &input,
            &destination,
            preset,
            &token,
        ));
    });
    receiver.await.unwrap_or_else(|_| {
        Err(CompressionError::Failed(
            "Compression worker stopped unexpectedly.".into(),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selecting_a_new_pdf_resets_destination_to_source_folder() {
        let base = std::env::temp_dir().join(format!("pdf-app-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&base);
        let input = base.join("sample.pdf");
        std::fs::write(&input, b"%PDF-1.4\ncontent").unwrap();
        let mut app = App {
            output_directory: Some(base.join("elsewhere")),
            ..App::default()
        };
        choose_pdf(&mut app, input.clone());
        assert_eq!(app.output_directory, None);
        assert_eq!(app.input.as_deref(), Some(input.as_path()));
        let _ = std::fs::remove_dir_all(base);
    }
}
