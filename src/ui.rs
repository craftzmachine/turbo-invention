use crate::app::{App, ExcelPhase, Message, Phase, Tab};
use crate::compression::{CompressionResult, Preset};
use crate::excel::{ExcelResult, TablePreview};
use crate::files;
use iced::widget::{button, column, container, progress_bar, row, scrollable, text};
use iced::{Alignment, Background, Border, Color, Element, Fill, Length, Theme};

pub(crate) fn view(app: &App) -> Element<'_, Message> {
    match app.tab {
        Tab::Compress => compression_view(app),
        Tab::Excel => excel_view(app),
    }
}

fn compression_view(app: &App) -> Element<'_, Message> {
    let busy = app.is_busy();
    let header = row![
        container(text("PDF").size(18).color(Color::WHITE))
            .padding(12)
            .style(|_| container::Style {
                background: Some(Background::Color(accent_color())),
                border: Border::default().rounded(12),
                ..container::Style::default()
            }),
        column![
            text("PDF Compressor").size(27).color(text_color()),
            text("A smaller file, ready to share.")
                .size(14)
                .color(muted_color())
        ]
        .spacing(3),
    ]
    .spacing(14)
    .align_y(Alignment::Center);
    let browse = button("Browse files")
        .on_press_maybe((!busy).then_some(Message::ChooseFile))
        .padding([10, 18])
        .style(secondary_button_style);
    let drop_zone = container(
        column![
            text("↓").size(30).color(accent_color()),
            text(if app.input.is_some() {
                "Drop another PDF to replace it"
            } else {
                "Drop your PDF here"
            })
            .size(19)
            .color(text_color()),
            text("or browse from your computer · PDF files only")
                .size(13)
                .color(muted_color()),
            browse,
        ]
        .spacing(10)
        .align_x(Alignment::Center),
    )
    .padding([20, 18])
    .width(Length::Fill)
    .center_x(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(if app.drag_hovered {
            Color::from_rgb8(30, 52, 82)
        } else {
            panel_color()
        })),
        border: Border::default()
            .rounded(18)
            .width(if app.drag_hovered { 2.0 } else { 1.0 })
            .color(if app.drag_hovered {
                accent_color()
            } else {
                edge_color()
            }),
        ..container::Style::default()
    });

    let mut content = column![
        header,
        tab_bar(app),
        text("COMPRESS A PDF").size(12).color(muted_color()),
        drop_zone
    ]
    .spacing(18)
    .width(Length::Fill);
    if let (Some(path), Some(size)) = (&app.input, app.input_size) {
        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Selected PDF".into());
        let source_folder = path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let file_card = container(
            column![
                row![
                    text("READY TO COMPRESS").size(11).color(accent_color()),
                    iced::widget::space::horizontal(),
                    text(files::format_bytes(size))
                        .size(13)
                        .color(muted_color())
                ]
                .align_y(Alignment::Center),
                text(filename).size(17).color(text_color()),
                text(source_folder).size(12).color(muted_color()),
            ]
            .spacing(8),
        )
        .padding(18)
        .width(Length::Fill)
        .style(panel_style);
        content = content.push(file_card);

        let destination = app.output_directory.as_deref().or_else(|| path.parent());
        let destination_name = destination
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| ".".into());
        let mut destination_row = row![
            column![
                text("SAVE LOCATION").size(11).color(accent_color()),
                text(destination_name).size(12).color(text_color())
            ]
            .spacing(5),
            iced::widget::space::horizontal(),
            button("Change")
                .on_press_maybe((!busy).then_some(Message::ChooseOutputFolder))
                .padding([8, 12])
                .style(secondary_button_style)
        ]
        .align_y(Alignment::Center)
        .spacing(10);
        if app.output_directory.is_some() {
            destination_row = destination_row.push(
                button("Use source folder")
                    .on_press_maybe((!busy).then_some(Message::ResetOutputFolder))
                    .padding([8, 12])
                    .style(secondary_button_style),
            );
        }
        content = content.push(
            container(destination_row)
                .padding(14)
                .width(Length::Fill)
                .style(panel_style),
        );
    }

    content = content.push(text("COMPRESSION PRESET").size(12).color(muted_color()));
    content = content.push(
        row![
            preset_card(app.preset, Preset::Screen, busy),
            preset_card(app.preset, Preset::Ebook, busy),
            preset_card(app.preset, Preset::Print, busy)
        ]
        .spacing(10)
        .width(Length::Fill),
    );

    content = content.push(
        button(if busy {
            "Compressing…"
        } else {
            "Compress PDF  →"
        })
        .on_press_maybe((!busy && app.input.is_some()).then_some(Message::Compress))
        .padding([14, 20])
        .width(Length::Fill)
        .style(primary_button_style),
    );
    if busy {
        let elapsed = app
            .started_at
            .map(|started| format_elapsed(started.elapsed().as_secs()))
            .unwrap_or_else(|| "0:00".into());
        let (label, cancel_button) = if app.phase == Phase::Cancelling {
            ("Stopping Ghostscript…", None)
        } else {
            (
                "Compressing your PDF",
                Some(
                    button("Cancel")
                        .on_press(Message::CancelCompression)
                        .padding([8, 14])
                        .style(secondary_button_style),
                ),
            )
        };
        let mut status_row = row![
            text(label).size(13).color(text_color()),
            iced::widget::space::horizontal(),
            text(format!("Elapsed {elapsed}"))
                .size(12)
                .color(muted_color())
        ]
        .align_y(Alignment::Center)
        .spacing(10);
        if let Some(button) = cancel_button {
            status_row = status_row.push(button);
        }
        content = content.push(
            container(
                column![
                    status_row,
                    progress_bar(0.0..=100.0, app.progress),
                    text("Progress is indeterminate while Ghostscript processes pages.")
                        .size(11)
                        .color(muted_color())
                ]
                .spacing(10),
            )
            .width(Length::Fill)
            .padding(16)
            .style(panel_style),
        );
    }
    if let Some(result) = &app.result {
        content = content.push(result_card(result));
    }
    if !app.status.is_empty() {
        content = content.push(
            container(
                text(&app.status)
                    .size(13)
                    .color(Color::from_rgb8(255, 193, 191)),
            )
            .padding(14)
            .width(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgb8(55, 31, 43))),
                border: Border::default()
                    .rounded(12)
                    .color(Color::from_rgb8(117, 61, 72)),
                ..container::Style::default()
            }),
        );
    }
    container(scrollable(content).height(Fill))
        .padding(30)
        .width(Fill)
        .height(Fill)
        .center_x(Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb8(12, 18, 31))),
            ..container::Style::default()
        })
        .into()
}

fn tab_bar(app: &App) -> Element<'static, Message> {
    row![
        tab_button("Compress PDF", Tab::Compress, app.tab, app.is_busy()),
        tab_button("PDF to Excel", Tab::Excel, app.tab, app.is_busy())
    ]
    .spacing(8)
    .into()
}

fn tab_button(
    title: &'static str,
    tab: Tab,
    selected: Tab,
    disabled: bool,
) -> Element<'static, Message> {
    button(title)
        .on_press_maybe((!disabled).then_some(Message::TabSelected(tab)))
        .padding([9, 16])
        .style(move |_, status| button::Style {
            background: Some(Background::Color(if tab == selected {
                Color::from_rgb8(30, 51, 79)
            } else if status == button::Status::Hovered {
                Color::from_rgb8(42, 57, 80)
            } else {
                panel_color()
            })),
            text_color: text_color(),
            border: Border::default().rounded(12).color(if tab == selected {
                accent_color()
            } else {
                edge_color()
            }),
            ..button::Style::default()
        })
        .into()
}

fn excel_view(app: &App) -> Element<'_, Message> {
    let busy = app.is_busy();
    let header = row![
        container(text("XLSX").size(13).color(Color::WHITE))
            .padding(12)
            .style(|_| container::Style {
                background: Some(Background::Color(accent_color())),
                border: Border::default().rounded(12),
                ..container::Style::default()
            }),
        column![
            text("PDF to Excel").size(27).color(text_color()),
            text("Turn PDF tables into an editable workbook.")
                .size(14)
                .color(muted_color())
        ]
        .spacing(3),
    ]
    .spacing(14)
    .align_y(Alignment::Center);
    let browse = button("Browse PDF")
        .on_press_maybe((!busy).then_some(Message::ExcelChooseFile))
        .padding([10, 18])
        .style(secondary_button_style);
    let file_name = app
        .excel
        .input
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned());
    let drop_zone = container(
        column![
            text("▦").size(28).color(accent_color()),
            text(file_name.unwrap_or_else(|| "Drop a PDF to find its tables".into()))
                .size(18)
                .color(text_color()),
            text("Text-based PDFs · one worksheet per detected table")
                .size(13)
                .color(muted_color()),
            browse,
        ]
        .spacing(9)
        .align_x(Alignment::Center),
    )
    .padding([18, 16])
    .width(Length::Fill)
    .center_x(Length::Fill)
    .style(|_| container::Style {
        background: Some(Background::Color(panel_color())),
        border: Border::default().rounded(18).color(edge_color()),
        ..container::Style::default()
    });

    let mut content = column![header, tab_bar(app), drop_zone]
        .spacing(16)
        .width(Length::Fill);
    if let Some(input) = &app.excel.input {
        let folder = app
            .excel
            .output_directory
            .as_deref()
            .or_else(|| input.parent())
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| ".".into());
        let mut location = row![
            column![
                text("SAVE LOCATION").size(11).color(accent_color()),
                text(folder).size(12).color(text_color())
            ]
            .spacing(5),
            iced::widget::space::horizontal(),
            button("Change")
                .on_press_maybe((!busy).then_some(Message::ExcelChooseOutputFolder))
                .padding([8, 12])
                .style(secondary_button_style)
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if app.excel.output_directory.is_some() {
            location = location.push(
                button("Use source folder")
                    .on_press_maybe((!busy).then_some(Message::ExcelResetOutputFolder))
                    .padding([8, 12])
                    .style(secondary_button_style),
            );
        }
        content = content.push(
            container(location)
                .padding(14)
                .width(Length::Fill)
                .style(panel_style),
        );
        if app.excel.tables.is_empty() && app.excel.result.is_none() {
            content = content.push(
                button(
                    if app.excel.phase == ExcelPhase::Extracting
                        || app.excel.phase == ExcelPhase::Cancelling
                    {
                        "Finding tables…"
                    } else {
                        "Find tables  →"
                    },
                )
                .on_press_maybe((!busy).then_some(Message::ExcelExtract))
                .padding([14, 20])
                .width(Length::Fill)
                .style(primary_button_style),
            );
        }
    }

    if matches!(
        app.excel.phase,
        ExcelPhase::Extracting | ExcelPhase::Exporting | ExcelPhase::Cancelling
    ) {
        let elapsed = app
            .excel
            .started_at
            .map(|started| format_elapsed(started.elapsed().as_secs()))
            .unwrap_or_else(|| "0:00".into());
        let total = app
            .excel
            .page_total
            .load(std::sync::atomic::Ordering::Acquire);
        let done = app
            .excel
            .pages_done
            .load(std::sync::atomic::Ordering::Acquire)
            .min(total);
        let extracting = app.excel.phase == ExcelPhase::Extracting;
        let heading = if app.excel.phase == ExcelPhase::Cancelling {
            "Cancelling…"
        } else if extracting {
            "Extracting tables"
        } else {
            "Writing workbook"
        };
        let detail = if app.excel.phase == ExcelPhase::Cancelling {
            "Stopping workers and cleaning up…".into()
        } else if extracting && total > 0 {
            format!("Page {done} of {total}")
        } else if extracting {
            "Preparing pages…".into()
        } else {
            format!("Elapsed {elapsed}")
        };
        let value = if extracting && total > 0 {
            done as f32 / total as f32 * 100.0
        } else {
            app.excel.progress
        };
        let mut progress_row = row![
            text(heading).size(13).color(text_color()),
            iced::widget::space::horizontal(),
            text(detail).size(12).color(muted_color())
        ]
        .align_y(Alignment::Center);
        if app.excel.phase != ExcelPhase::Cancelling {
            progress_row = progress_row.push(
                button("Cancel")
                    .on_press(Message::ExcelCancel)
                    .padding([8, 14])
                    .style(secondary_button_style),
            );
        }
        content = content.push(
            container(column![progress_row, progress_bar(0.0..=100.0, value)].spacing(10))
                .padding(16)
                .width(Length::Fill)
                .style(panel_style),
        );
    }

    if !app.excel.tables.is_empty() && app.excel.result.is_none() {
        let list = app.excel.tables.iter().enumerate().fold(
            column![
                text(format!("{} TABLES FOUND", app.excel.tables.len()))
                    .size(11)
                    .color(accent_color())
            ]
            .spacing(7),
            |column, (index, table)| {
                column.push(
                    button(
                        column![
                            text(table.title()).size(12).color(text_color()),
                            text(format!(
                                "{} rows · {} columns",
                                table.rows.len(),
                                table.rows.iter().map(Vec::len).max().unwrap_or(0)
                            ))
                            .size(10)
                            .color(muted_color())
                        ]
                        .spacing(3)
                        .align_x(Alignment::Start),
                    )
                    .on_press(Message::ExcelSelectTable(index))
                    .padding(10)
                    .width(Length::Fill)
                    .style(move |_, _| button::Style {
                        background: Some(Background::Color(if index == app.excel.selected_table {
                            Color::from_rgb8(30, 51, 79)
                        } else {
                            panel_color()
                        })),
                        text_color: text_color(),
                        border: Border::default().rounded(10).color(
                            if index == app.excel.selected_table {
                                accent_color()
                            } else {
                                edge_color()
                            },
                        ),
                        ..button::Style::default()
                    }),
                )
            },
        );
        let selected = app.excel.tables.get(app.excel.selected_table);
        let preview = selected.map(table_preview).unwrap_or_else(|| {
            container(text("Select a detected table to preview it.").color(muted_color()))
                .padding(14)
                .into()
        });
        content = content.push(
            row![
                container(list)
                    .width(Length::Fixed(190.0))
                    .padding(10)
                    .style(panel_style),
                preview
            ]
            .spacing(12)
            .height(Length::Fixed(330.0)),
        );
        content = content.push(
            button("Export to Excel  →")
                .on_press_maybe((!busy).then_some(Message::ExcelExport))
                .padding([14, 20])
                .width(Length::Fill)
                .style(primary_button_style),
        );
    }
    if let Some(result) = &app.excel.result {
        content = content.push(excel_result_card(result));
    }
    if !app.excel.status.is_empty() {
        content = content.push(
            container(
                text(&app.excel.status)
                    .size(13)
                    .color(Color::from_rgb8(255, 193, 191)),
            )
            .padding(14)
            .width(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgb8(55, 31, 43))),
                border: Border::default()
                    .rounded(12)
                    .color(Color::from_rgb8(117, 61, 72)),
                ..container::Style::default()
            }),
        );
    }
    container(scrollable(content).height(Fill))
        .padding(30)
        .width(Fill)
        .height(Fill)
        .center_x(Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb8(12, 18, 31))),
            ..container::Style::default()
        })
        .into()
}

fn table_preview(table: &TablePreview) -> Element<'_, Message> {
    let mut grid = column![
        text(format!("{} · Preview", table.title()))
            .size(14)
            .color(accent_color())
    ]
    .spacing(5);
    if table.rows.len() > 100 {
        grid = grid.push(
            text(format!(
                "Showing the first 100 of {} rows",
                table.rows.len()
            ))
            .size(11)
            .color(muted_color()),
        );
    }
    for row in table.rows.iter().take(100) {
        let mut cells = row![].spacing(2);
        for cell in row {
            cells = cells.push(
                container(text(cell).size(12).color(text_color()))
                    .padding(7)
                    .width(Length::Fill)
                    .style(panel_style),
            );
        }
        grid = grid.push(cells);
    }
    container(scrollable(grid).height(Fill))
        .padding(10)
        .width(Length::Fill)
        .height(Fill)
        .style(panel_style)
        .into()
}

fn excel_result_card(result: &ExcelResult) -> Element<'_, Message> {
    container(
        column![
            text("EXCEL WORKBOOK READY").size(11).color(accent_color()),
            text(format!("{} tables exported", result.table_count))
                .size(21)
                .color(text_color()),
            text(format!("{} pages scanned", result.page_count))
                .size(13)
                .color(muted_color()),
            text(result.output.display().to_string())
                .size(12)
                .color(text_color()),
            row![
                button("Open Excel file")
                    .on_press(Message::OpenExcelFile)
                    .padding([10, 15])
                    .style(secondary_button_style),
                button("Open output folder")
                    .on_press(Message::OpenExcelFolder)
                    .padding([10, 15])
                    .style(secondary_button_style),
                button("Convert another")
                    .on_press(Message::ExcelReset)
                    .padding([10, 15])
                    .style(primary_button_style)
            ]
            .spacing(8)
        ]
        .spacing(11),
    )
    .padding(18)
    .width(Length::Fill)
    .style(|_| container::Style {
        background: Some(Background::Color(Color::from_rgb8(19, 39, 49))),
        border: Border::default()
            .rounded(16)
            .color(Color::from_rgb8(43, 91, 82)),
        ..container::Style::default()
    })
    .into()
}

fn preset_card(selected: Preset, preset: Preset, disabled: bool) -> Element<'static, Message> {
    let chosen = selected == preset;
    button(
        column![
            text(preset.title()).size(15).color(text_color()),
            text(preset.description()).size(12).color(muted_color())
        ]
        .spacing(5)
        .align_x(Alignment::Start),
    )
    .on_press_maybe((!disabled).then_some(Message::PresetChanged(preset)))
    .padding(15)
    .width(Length::Fill)
    .style(move |_, status| button::Style {
        background: Some(Background::Color(if chosen {
            Color::from_rgb8(30, 51, 79)
        } else if status == button::Status::Hovered {
            Color::from_rgb8(31, 42, 62)
        } else {
            panel_color()
        })),
        text_color: text_color(),
        border: Border::default()
            .rounded(14)
            .width(if chosen { 1.5 } else { 1.0 })
            .color(if chosen { accent_color() } else { edge_color() }),
        ..button::Style::default()
    })
    .into()
}

fn result_card(result: &CompressionResult) -> Element<'_, Message> {
    let change = files::size_change(result.input_size, result.output_size);
    let change_amount = change.amount.clone();
    let change_detail = change.detail.clone();
    let label = match change.saved {
        Some(true) => "SAVED",
        Some(false) => "SIZE CHANGE",
        None => "NO CHANGE",
    };
    let folder = result
        .output
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    container(
        column![
            text("COMPRESSION COMPLETE").size(11).color(accent_color()),
            text(change_amount.clone()).size(23).color(text_color()),
            text(change_detail).size(13).color(muted_color()),
            row![
                metric_card("ORIGINAL", files::format_bytes(result.input_size), None),
                metric_card("COMPRESSED", files::format_bytes(result.output_size), None),
                metric_card(label, change_amount, change.saved)
            ]
            .spacing(10)
            .width(Length::Fill),
            text(result.output.display().to_string())
                .size(13)
                .color(text_color()),
            text(folder).size(12).color(muted_color()),
            row![
                button("Open compressed PDF")
                    .on_press(Message::OpenCompressedFile)
                    .padding([10, 15])
                    .style(secondary_button_style),
                button("Open output folder")
                    .on_press(Message::OpenOutputFolder)
                    .padding([10, 15])
                    .style(secondary_button_style),
                button("Compress another")
                    .on_press(Message::CompressAnother)
                    .padding([10, 15])
                    .style(primary_button_style)
            ]
            .spacing(8),
        ]
        .spacing(12),
    )
    .padding(18)
    .width(Length::Fill)
    .style(|_| container::Style {
        background: Some(Background::Color(Color::from_rgb8(19, 39, 49))),
        border: Border::default()
            .rounded(16)
            .color(Color::from_rgb8(43, 91, 82)),
        ..container::Style::default()
    })
    .into()
}

fn metric_card(
    label: &'static str,
    value: String,
    saved: Option<bool>,
) -> Element<'static, Message> {
    let color = match saved {
        Some(true) => Color::from_rgb8(114, 224, 184),
        Some(false) => Color::from_rgb8(255, 194, 133),
        None => text_color(),
    };
    container(
        column![
            text(label).size(10).color(muted_color()),
            text(value).size(15).color(color)
        ]
        .spacing(6),
    )
    .padding(12)
    .width(Length::Fill)
    .style(panel_style)
    .into()
}

fn format_elapsed(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
fn panel_style(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel_color())),
        border: Border::default().rounded(14).color(edge_color()),
        ..container::Style::default()
    }
}
fn primary_button_style(_: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Disabled => Color::from_rgb8(57, 76, 102),
        button::Status::Hovered => Color::from_rgb8(91, 169, 255),
        button::Status::Pressed => Color::from_rgb8(48, 122, 206),
        button::Status::Active => accent_color(),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: Color::WHITE,
        border: Border::default().rounded(12),
        ..button::Style::default()
    }
}
fn secondary_button_style(_: &Theme, status: button::Status) -> button::Style {
    button::Style {
        background: Some(Background::Color(if status == button::Status::Hovered {
            Color::from_rgb8(42, 57, 80)
        } else {
            Color::from_rgb8(34, 46, 66)
        })),
        text_color: text_color(),
        border: Border::default().rounded(11).color(edge_color()),
        ..button::Style::default()
    }
}
fn panel_color() -> Color {
    Color::from_rgb8(21, 31, 49)
}
fn edge_color() -> Color {
    Color::from_rgb8(43, 58, 81)
}
fn accent_color() -> Color {
    Color::from_rgb8(66, 150, 242)
}
fn text_color() -> Color {
    Color::from_rgb8(238, 243, 250)
}
fn muted_color() -> Color {
    Color::from_rgb8(154, 170, 194)
}
