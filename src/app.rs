use crate::compression::{self, CancellationToken, CompressionError, CompressionResult, Preset};
use crate::excel::{self, ExcelResult, JobCancellation, TablePreview};
use crate::files;
use iced::{Subscription, Task, Theme};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Running,
    Cancelling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Tab {
    #[default]
    Compress,
    Excel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ExcelPhase {
    #[default]
    Idle,
    Extracting,
    Exporting,
    Cancelling,
}

pub(crate) struct ExcelState {
    pub(crate) input: Option<PathBuf>,
    pub(crate) output_directory: Option<PathBuf>,
    pub(crate) tables: Vec<TablePreview>,
    pub(crate) selected_table: usize,
    pub(crate) phase: ExcelPhase,
    pub(crate) progress: f32,
    pub(crate) progress_direction: f32,
    pub(crate) pages_done: Arc<AtomicUsize>,
    pub(crate) page_total: Arc<AtomicUsize>,
    pub(crate) cancellation: Option<JobCancellation>,
    pub(crate) started_at: Option<Instant>,
    pub(crate) status: String,
    pub(crate) result: Option<ExcelResult>,
}

impl Default for ExcelState {
    fn default() -> Self {
        Self {
            input: None,
            output_directory: None,
            tables: Vec::new(),
            selected_table: 0,
            phase: ExcelPhase::Idle,
            progress: 0.0,
            progress_direction: 1.0,
            pages_done: Arc::new(AtomicUsize::new(0)),
            page_total: Arc::new(AtomicUsize::new(0)),
            cancellation: None,
            started_at: None,
            status: String::new(),
            result: None,
        }
    }
}

#[derive(Default)]
pub(crate) struct App {
    pub(crate) tab: Tab,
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
    pub(crate) excel: ExcelState,
}

impl App {
    pub(crate) fn is_busy(&self) -> bool {
        self.phase != Phase::Idle || self.excel.phase != ExcelPhase::Idle
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    TabSelected(Tab),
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
    ExcelChooseFile,
    ExcelFileChosen(Option<PathBuf>),
    ExcelChooseOutputFolder,
    ExcelOutputFolderChosen(Option<PathBuf>),
    ExcelResetOutputFolder,
    ExcelExtract,
    ExcelExtractionFinished(Result<(usize, Vec<TablePreview>), String>),
    ExcelSelectTable(usize),
    ExcelExport,
    ExcelExportFinished(Result<ExcelResult, String>),
    ExcelCancel,
    ExcelReset,
    OpenExcelFile,
    OpenExcelFolder,
    ProgressTick,
    CompressionFinished(Result<CompressionResult, CompressionError>),
}

pub(crate) fn theme(_: &App) -> Theme {
    Theme::Dark
}

pub(crate) fn subscription(app: &App) -> Subscription<Message> {
    let progress = if app.is_busy() {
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
            std::thread::sleep(Duration::from_millis(100));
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
        Message::TabSelected(tab) if !app.is_busy() => {
            app.tab = tab;
            Task::none()
        }
        Message::TabSelected(_) => Task::none(),
        Message::ChooseFile if !app.is_busy() && app.tab == Tab::Compress => Task::perform(
            async {
                rfd::AsyncFileDialog::new()
                    .add_filter("PDF document", &["pdf"])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_path_buf())
            },
            Message::FileChosen,
        ),
        Message::ChooseFile => Task::none(),
        Message::FileChosen(Some(path)) => {
            choose_compression_pdf(app, path);
            Task::none()
        }
        Message::FileChosen(None) => Task::none(),
        Message::ChooseOutputFolder if !app.is_busy() && app.input.is_some() => Task::perform(
            async {
                rfd::AsyncFileDialog::new()
                    .pick_folder()
                    .await
                    .map(|folder| folder.path().to_path_buf())
            },
            Message::OutputFolderChosen,
        ),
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
        Message::FileDropped(path) if !app.is_busy() && app.tab == Tab::Compress => {
            app.drag_hovered = false;
            choose_compression_pdf(app, path);
            Task::none()
        }
        Message::FileDropped(path) if !app.is_busy() && app.tab == Tab::Excel => {
            choose_excel_pdf(app, path);
            Task::none()
        }
        Message::FileDropped(_) => Task::none(),
        Message::DragHover(value) if !app.is_busy() && app.tab == Tab::Compress => {
            app.drag_hovered = value;
            Task::none()
        }
        Message::DragHover(_) => Task::none(),
        Message::PresetChanged(preset) if !app.is_busy() => {
            app.preset = preset;
            Task::none()
        }
        Message::PresetChanged(_) => Task::none(),
        Message::Compress if !app.is_busy() && app.tab == Tab::Compress => {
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
            let cancellation = CancellationToken::default();
            app.cancellation = Some(cancellation.clone());
            app.phase = Phase::Running;
            app.progress = 0.0;
            app.progress_direction = 1.0;
            app.started_at = Some(Instant::now());
            app.status = "Compressing… this may take a moment.".into();
            app.result = None;
            Task::perform(
                run_compression(input, destination, preset, cancellation),
                Message::CompressionFinished,
            )
        }
        Message::Compress => Task::none(),
        Message::CancelCompression if app.phase == Phase::Running => {
            if let Some(cancellation) = &app.cancellation {
                cancellation.cancel();
            }
            app.phase = Phase::Cancelling;
            app.status = "Stopping Ghostscript and cleaning temporary output…".into();
            Task::none()
        }
        Message::CancelCompression => Task::none(),
        Message::CompressAnother if !app.is_busy() => {
            app.input = None;
            app.input_size = None;
            app.output_directory = None;
            app.result = None;
            app.status.clear();
            Task::none()
        }
        Message::CompressAnother => Task::none(),
        Message::OpenOutputFolder if !app.is_busy() => {
            if let Some(result) = &app.result {
                if let Some(folder) = result.output.parent() {
                    if let Err(error) = files::open_folder(folder) {
                        app.status = error;
                    }
                }
            }
            Task::none()
        }
        Message::OpenOutputFolder => Task::none(),
        Message::OpenCompressedFile if !app.is_busy() => {
            if let Some(result) = &app.result {
                if let Err(error) = files::open_file(&result.output) {
                    app.status = error;
                }
            }
            Task::none()
        }
        Message::OpenCompressedFile => Task::none(),
        Message::ExcelChooseFile if !app.is_busy() && app.tab == Tab::Excel => Task::perform(
            async {
                rfd::AsyncFileDialog::new()
                    .add_filter("PDF document", &["pdf"])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_path_buf())
            },
            Message::ExcelFileChosen,
        ),
        Message::ExcelChooseFile => Task::none(),
        Message::ExcelFileChosen(Some(path)) => {
            choose_excel_pdf(app, path);
            Task::none()
        }
        Message::ExcelFileChosen(None) => Task::none(),
        Message::ExcelChooseOutputFolder if !app.is_busy() && app.excel.input.is_some() => {
            Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .pick_folder()
                        .await
                        .map(|folder| folder.path().to_path_buf())
                },
                Message::ExcelOutputFolderChosen,
            )
        }
        Message::ExcelChooseOutputFolder => Task::none(),
        Message::ExcelOutputFolderChosen(Some(path)) => {
            if path.is_dir() {
                app.excel.output_directory = Some(path);
                app.excel.status.clear();
            } else {
                app.excel.status = "Choose an existing destination folder.".into();
            }
            Task::none()
        }
        Message::ExcelOutputFolderChosen(None) => Task::none(),
        Message::ExcelResetOutputFolder => {
            app.excel.output_directory = None;
            app.excel.status.clear();
            Task::none()
        }
        Message::ExcelExtract if !app.is_busy() && app.excel.input.is_some() => {
            let input = app.excel.input.clone().expect("guarded above");
            let cancellation = JobCancellation::default();
            app.excel.cancellation = Some(cancellation.clone());
            app.excel.phase = ExcelPhase::Extracting;
            app.excel.progress = 0.0;
            app.excel.progress_direction = 1.0;
            app.excel.pages_done.store(0, Ordering::Release);
            app.excel.page_total.store(0, Ordering::Release);
            app.excel.started_at = Some(Instant::now());
            app.excel.tables.clear();
            app.excel.result = None;
            app.excel.status = "Scanning pages for tables…".into();
            Task::perform(
                run_extraction(
                    input,
                    cancellation,
                    app.excel.pages_done.clone(),
                    app.excel.page_total.clone(),
                ),
                Message::ExcelExtractionFinished,
            )
        }
        Message::ExcelExtract => Task::none(),
        Message::ExcelExtractionFinished(result) => {
            app.excel.phase = ExcelPhase::Idle;
            app.excel.cancellation = None;
            app.excel.started_at = None;
            app.excel.progress = 0.0;
            match result {
                Ok((_, tables)) => {
                    app.excel.tables = tables;
                    app.excel.selected_table = 0;
                    app.excel.status.clear();
                }
                Err(error) => app.excel.status = error,
            }
            Task::none()
        }
        Message::ExcelSelectTable(index) if index < app.excel.tables.len() => {
            app.excel.selected_table = index;
            Task::none()
        }
        Message::ExcelSelectTable(_) => Task::none(),
        Message::ExcelExport if !app.is_busy() && !app.excel.tables.is_empty() => {
            let input = app
                .excel
                .input
                .clone()
                .expect("tables require an input PDF");
            let destination = app
                .excel
                .output_directory
                .clone()
                .or_else(|| input.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."));
            let tables = app.excel.tables.clone();
            let page_count = app.excel.page_total.load(Ordering::Acquire);
            let cancellation = JobCancellation::default();
            app.excel.cancellation = Some(cancellation.clone());
            app.excel.phase = ExcelPhase::Exporting;
            app.excel.progress = 0.0;
            app.excel.progress_direction = 1.0;
            app.excel.started_at = Some(Instant::now());
            app.excel.status = "Building the Excel workbook…".into();
            Task::perform(
                run_export(input, destination, tables, page_count, cancellation),
                Message::ExcelExportFinished,
            )
        }
        Message::ExcelExport => Task::none(),
        Message::ExcelCancel
            if matches!(
                app.excel.phase,
                ExcelPhase::Extracting | ExcelPhase::Exporting
            ) =>
        {
            if let Some(cancellation) = &app.excel.cancellation {
                cancellation.cancel();
            }
            app.excel.phase = ExcelPhase::Cancelling;
            app.excel.status = "Cancelling and removing temporary output…".into();
            Task::none()
        }
        Message::ExcelCancel => Task::none(),
        Message::ExcelExportFinished(result) => {
            app.excel.phase = ExcelPhase::Idle;
            app.excel.cancellation = None;
            app.excel.started_at = None;
            app.excel.progress = 0.0;
            match result {
                Ok(result) => {
                    app.excel.result = Some(result);
                    app.excel.status.clear();
                }
                Err(error) => app.excel.status = error,
            }
            Task::none()
        }
        Message::ExcelReset if app.excel.phase == ExcelPhase::Idle => {
            app.excel = ExcelState::default();
            Task::none()
        }
        Message::ExcelReset => Task::none(),
        Message::OpenExcelFile if !app.is_busy() => {
            if let Some(result) = &app.excel.result {
                if let Err(error) = files::open_file(&result.output) {
                    app.excel.status = error;
                }
            }
            Task::none()
        }
        Message::OpenExcelFile => Task::none(),
        Message::OpenExcelFolder if !app.is_busy() => {
            if let Some(result) = &app.excel.result {
                if let Some(folder) = result.output.parent() {
                    if let Err(error) = files::open_folder(folder) {
                        app.excel.status = error;
                    }
                }
            }
            Task::none()
        }
        Message::OpenExcelFolder => Task::none(),
        Message::ProgressTick if app.phase == Phase::Running => {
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
        Message::ProgressTick
            if matches!(
                app.excel.phase,
                ExcelPhase::Exporting | ExcelPhase::Cancelling
            ) || (app.excel.phase == ExcelPhase::Extracting
                && app.excel.page_total.load(Ordering::Acquire) == 0) =>
        {
            app.excel.progress += app.excel.progress_direction * 2.5;
            if app.excel.progress >= 100.0 {
                app.excel.progress = 100.0;
                app.excel.progress_direction = -1.0;
            } else if app.excel.progress <= 0.0 {
                app.excel.progress = 0.0;
                app.excel.progress_direction = 1.0;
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

fn choose_compression_pdf(app: &mut App, path: PathBuf) {
    match files::validate_input(&path).and_then(|()| {
        std::fs::metadata(&path)
            .map(|metadata| metadata.len())
            .map_err(|error| format!("Could not read the PDF size: {error}"))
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

fn choose_excel_pdf(app: &mut App, path: PathBuf) {
    match files::validate_input(&path) {
        Ok(()) => {
            app.excel.input = Some(path);
            app.excel.output_directory = None;
            app.excel.tables.clear();
            app.excel.selected_table = 0;
            app.excel.result = None;
            app.excel.page_total.store(0, Ordering::Release);
            app.excel.pages_done.store(0, Ordering::Release);
            app.excel.status.clear();
        }
        Err(error) => app.excel.status = error,
    }
}

async fn run_compression(
    input: PathBuf,
    destination: PathBuf,
    preset: Preset,
    cancellation: CancellationToken,
) -> Result<CompressionResult, CompressionError> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(compression::compress_pdf(
            &input,
            &destination,
            preset,
            &cancellation,
        ));
    });
    receiver.await.unwrap_or_else(|_| {
        Err(CompressionError::Failed(
            "Compression worker stopped unexpectedly.".into(),
        ))
    })
}

async fn run_extraction(
    input: PathBuf,
    cancellation: JobCancellation,
    pages_done: Arc<AtomicUsize>,
    page_total: Arc<AtomicUsize>,
) -> Result<(usize, Vec<TablePreview>), String> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let result =
            excel::extract_tables_parallel(&input, &cancellation, &pages_done, &page_total);
        let _ = sender.send(result);
    });
    receiver
        .await
        .unwrap_or_else(|_| Err("The PDF extraction worker stopped unexpectedly.".into()))
}

async fn run_export(
    input: PathBuf,
    destination: PathBuf,
    tables: Vec<TablePreview>,
    page_count: usize,
    cancellation: JobCancellation,
) -> Result<ExcelResult, String> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let result = (|| {
            let output = files::next_excel_output_path(&input, &destination)?;
            let temporary = files::temporary_output_path(&output)?;
            if let Err(error) = excel::write_workbook(&tables, &temporary, &cancellation) {
                let _ = std::fs::remove_file(&temporary);
                return Err(error);
            }
            if cancellation.is_cancelled() {
                let _ = std::fs::remove_file(&temporary);
                return Err("Export cancelled; temporary workbook removed.".into());
            }
            let bytes = match std::fs::read(&temporary) {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = std::fs::remove_file(&temporary);
                    return Err(format!("Could not verify the workbook output: {error}"));
                }
            };
            if !bytes.starts_with(b"PK\x03\x04") {
                let _ = std::fs::remove_file(&temporary);
                return Err("The generated Excel workbook is invalid.".into());
            }
            let output = files::publish_without_overwrite(&temporary, &output)?;
            Ok(ExcelResult {
                output,
                page_count,
                table_count: tables.len(),
            })
        })();
        let _ = sender.send(result);
    });
    receiver
        .await
        .unwrap_or_else(|_| Err("The Excel export worker stopped unexpectedly.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selecting_a_new_compression_pdf_resets_destination_to_source_folder() {
        let base = std::env::temp_dir().join(format!("pdf-app-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&base);
        let input = base.join("sample.pdf");
        std::fs::write(&input, b"%PDF-1.4\ncontent").unwrap();
        let mut app = App {
            output_directory: Some(base.join("elsewhere")),
            ..App::default()
        };
        choose_compression_pdf(&mut app, input.clone());
        assert_eq!(app.output_directory, None);
        assert_eq!(app.input.as_deref(), Some(input.as_path()));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn excel_pdf_selection_resets_its_destination_and_previous_preview() {
        let base = std::env::temp_dir().join(format!("pdf-app-excel-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&base);
        let input = base.join("sample.pdf");
        std::fs::write(&input, b"%PDF-1.4\ncontent").unwrap();
        let mut app = App::default();
        app.excel.output_directory = Some(base.join("old-destination"));
        app.excel.tables.push(TablePreview {
            page_number: 1,
            table_number: 1,
            rows: vec![vec!["old".into()]],
        });
        choose_excel_pdf(&mut app, input.clone());
        assert_eq!(app.excel.output_directory, None);
        assert!(app.excel.tables.is_empty());
        assert_eq!(app.excel.input.as_deref(), Some(input.as_path()));
        let _ = std::fs::remove_dir_all(base);
    }
}
