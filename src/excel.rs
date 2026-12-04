use pdf_oxide::PdfDocument;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const MAX_WORKERS: usize = 8;
const INPUT_MEMORY_BUDGET: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TablePreview {
    pub(crate) page_number: usize,
    pub(crate) table_number: usize,
    pub(crate) rows: Vec<Vec<String>>,
}

impl TablePreview {
    pub(crate) fn title(&self) -> String {
        format!("Page {} · Table {}", self.page_number, self.table_number)
    }

    pub(crate) fn sheet_name(&self) -> String {
        format!("P{} T{}", self.page_number, self.table_number)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ExcelResult {
    pub(crate) output: PathBuf,
    pub(crate) page_count: usize,
    pub(crate) table_count: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct JobCancellation(Arc<AtomicBool>);

impl JobCancellation {
    pub(crate) fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub(crate) fn worker_count(page_count: usize, input_bytes: u64, available: usize) -> usize {
    if page_count == 0 {
        return 1;
    }
    let memory_limit = if input_bytes == 0 {
        MAX_WORKERS
    } else {
        (INPUT_MEMORY_BUDGET / input_bytes).max(1) as usize
    };
    page_count
        .min(available.max(1))
        .min(MAX_WORKERS)
        .min(memory_limit)
        .max(1)
}

pub(crate) fn extract_tables_parallel(
    input: &Path,
    cancellation: &JobCancellation,
    pages_done: &AtomicUsize,
    page_total: &AtomicUsize,
) -> Result<(usize, Vec<TablePreview>), String> {
    extract_tables_with_worker_limit(input, cancellation, pages_done, page_total, None)
}

fn extract_tables_with_worker_limit(
    input: &Path,
    cancellation: &JobCancellation,
    pages_done: &AtomicUsize,
    page_total: &AtomicUsize,
    worker_limit: Option<usize>,
) -> Result<(usize, Vec<TablePreview>), String> {
    if cancellation.is_cancelled() {
        return Err("Conversion cancelled.".into());
    }
    let document = PdfDocument::open(input)
        .map_err(|error| format!("Could not open this PDF for table extraction: {error}"))?;
    let page_count = document
        .page_count()
        .map_err(|error| format!("Could not read the PDF page count: {error}"))?;
    drop(document);
    page_total.store(page_count, Ordering::Release);
    pages_done.store(0, Ordering::Release);

    if page_count == 0 {
        return Err("This PDF does not contain any pages.".into());
    }

    let input_bytes = fs::metadata(input)
        .map_err(|error| format!("Could not read the PDF file size: {error}"))?
        .len();
    let available = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    let mut workers = worker_count(page_count, input_bytes, available);
    if let Some(limit) = worker_limit {
        workers = workers.min(limit.max(1));
    }
    let base_chunk = page_count / workers;
    let extra_pages = page_count % workers;
    let mut next_page = 0;
    let chunks: Vec<Vec<usize>> = (0..workers)
        .map(|worker| {
            let chunk_len = base_chunk + usize::from(worker < extra_pages);
            let chunk = (next_page..next_page + chunk_len).collect();
            next_page += chunk_len;
            chunk
        })
        .collect();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .map_err(|error| format!("Could not start conversion workers: {error}"))?;

    let extracted: Result<Vec<Vec<TablePreview>>, String> = pool.install(|| {
        chunks
            .par_iter()
            .map(|chunk| {
                let document = PdfDocument::open(input).map_err(|error| {
                    format!("A conversion worker could not open the PDF: {error}")
                })?;
                let mut chunk_tables = Vec::new();
                for &page_index in chunk {
                    if cancellation.is_cancelled() {
                        return Err("Conversion cancelled.".into());
                    }
                    let tables = document.extract_tables(page_index).map_err(|error| {
                        format!(
                            "Could not extract tables from page {}: {error}",
                            page_index + 1
                        )
                    })?;
                    for (table_index, table) in tables.into_iter().enumerate() {
                        if table.is_empty() || table.rows.is_empty() {
                            continue;
                        }
                        let rows = table
                            .rows
                            .into_iter()
                            .map(|row| {
                                let mut cells = Vec::new();
                                for cell in row.cells {
                                    cells.push(cell.text.trim().to_string());
                                    cells.extend(std::iter::repeat_n(
                                        String::new(),
                                        cell.colspan.saturating_sub(1) as usize,
                                    ));
                                }
                                cells.resize(cells.len().max(table.col_count), String::new());
                                cells
                            })
                            .collect();
                        chunk_tables.push(TablePreview {
                            page_number: page_index + 1,
                            table_number: table_index + 1,
                            rows,
                        });
                    }
                    pages_done.fetch_add(1, Ordering::AcqRel);
                }
                Ok(chunk_tables)
            })
            .collect()
    });

    if cancellation.is_cancelled() {
        return Err("Conversion cancelled.".into());
    }
    let tables: Vec<TablePreview> = extracted?.into_iter().flatten().collect();
    if tables.is_empty() {
        return Err("No tables were detected. The PDF may be scanned or may not contain tabular data; OCR is not supported yet.".into());
    }
    Ok((page_count, tables))
}

pub(crate) fn write_workbook(
    tables: &[TablePreview],
    temporary_path: &Path,
    cancellation: &JobCancellation,
) -> Result<(), String> {
    if tables.is_empty() {
        return Err("There are no detected tables to export.".into());
    }
    let mut workbook = rust_xlsxwriter::Workbook::new();
    for table in tables {
        if cancellation.is_cancelled() {
            return Err("Export cancelled.".into());
        }
        let sheet_name = table.sheet_name();
        let worksheet = workbook
            .add_worksheet()
            .set_name(&sheet_name)
            .map_err(|error| format!("Could not create an Excel worksheet: {error}"))?;
        for (row_index, row) in table.rows.iter().enumerate() {
            if cancellation.is_cancelled() {
                return Err("Export cancelled.".into());
            }
            for (column_index, value) in row.iter().enumerate() {
                let row_index = u32::try_from(row_index)
                    .map_err(|_| "This table exceeds Excel's row limit.".to_string())?;
                let column_index = u16::try_from(column_index)
                    .map_err(|_| "This table exceeds Excel's column limit.".to_string())?;
                worksheet
                    .write_string(row_index, column_index, value)
                    .map_err(|error| format!("Could not write table data to Excel: {error}"))?;
            }
        }
        if table.rows.first().is_some_and(|row| !row.is_empty()) {
            worksheet
                .set_column_width(0, 28.0)
                .map_err(|error| format!("Could not format the Excel worksheet: {error}"))?;
        }
    }
    if cancellation.is_cancelled() {
        return Err("Export cancelled.".into());
    }
    workbook
        .save(temporary_path)
        .map_err(|error| format!("Could not save the Excel workbook: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("pdf-excel-test-{id}"));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn make_table_pdf(path: &Path) {
        let page_stream = |first_value: &str| {
            format!(
                "35 155 m 200 155 l S\n35 125 m 200 125 l S\n35 95 m 200 95 l S\n35 65 m 200 65 l S\n35 155 m 35 65 l S\n130 155 m 130 65 l S\n200 155 m 200 65 l S\nBT /F1 10 Tf 40 140 Td (Item) Tj 100 0 Td (Qty) Tj -100 -30 Td ({first_value}) Tj 100 0 Td (3) Tj -100 -30 Td (Book) Tj 100 0 Td (2) Tj ET"
            )
        };
        let stream_object = |content: String| {
            format!(
                "<< /Length {} >>\nstream\n{}\nendstream",
                content.len(),
                content
            )
        };
        let objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 250 200] /Resources << /Font << /F1 7 0 R >> >> /Contents 4 0 R >>".to_string(),
            stream_object(page_stream("Pen")),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 250 200] /Resources << /Font << /F1 7 0 R >> >> /Contents 6 0 R >>".to_string(),
            stream_object(page_stream("Pencil")),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            write!(bytes, "{} 0 obj\n{}\nendobj\n", index + 1, object).unwrap();
        }
        let xref_offset = bytes.len();
        write!(
            bytes,
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        )
        .unwrap();
        for offset in offsets {
            write!(bytes, "{offset:010} 00000 n \n").unwrap();
        }
        write!(
            bytes,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF",
            objects.len() + 1
        )
        .unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn worker_count_is_bounded_by_pages_cpu_and_memory() {
        assert_eq!(worker_count(3, 10, 16), 3);
        assert_eq!(worker_count(100, 10, 16), 8);
        assert_eq!(worker_count(100, 900 * 1024 * 1024, 16), 1);
        assert_eq!(worker_count(0, 10, 16), 1);
    }

    #[test]
    fn extraction_honors_cancellation_before_opening_the_input() {
        let cancellation = JobCancellation::default();
        cancellation.cancel();
        let result = extract_tables_parallel(
            Path::new("does-not-exist.pdf"),
            &cancellation,
            &AtomicUsize::new(0),
            &AtomicUsize::new(0),
        );
        assert_eq!(result.unwrap_err(), "Conversion cancelled.");
    }

    #[test]
    fn parallel_page_results_keep_input_order() {
        use rayon::prelude::*;
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap();
        let results = pool.install(|| {
            (0usize..24)
                .into_par_iter()
                .map(|page| {
                    std::thread::sleep(std::time::Duration::from_millis((24 - page) as u64 % 5));
                    page
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(results, (0usize..24).collect::<Vec<_>>());
    }

    #[test]
    fn extracts_real_tables_in_parallel_and_keeps_page_order() {
        let directory = temp_dir();
        let input = directory.join("two-pages.pdf");
        make_table_pdf(&input);
        let sequential_done = AtomicUsize::new(0);
        let sequential_total = AtomicUsize::new(0);
        let sequential = extract_tables_with_worker_limit(
            &input,
            &JobCancellation::default(),
            &sequential_done,
            &sequential_total,
            Some(1),
        )
        .unwrap();
        let done = AtomicUsize::new(0);
        let total = AtomicUsize::new(0);
        let parallel =
            extract_tables_parallel(&input, &JobCancellation::default(), &done, &total).unwrap();
        assert_eq!(parallel, sequential);
        let (page_count, tables) = parallel;
        assert_eq!(page_count, 2);
        assert_eq!(done.load(Ordering::Acquire), 2);
        assert_eq!(total.load(Ordering::Acquire), 2);
        assert!(tables.len() >= 2);
        assert!(tables.windows(2).all(|pair| {
            (pair[0].page_number, pair[0].table_number)
                <= (pair[1].page_number, pair[1].table_number)
        }));
        let page_one = tables.iter().find(|table| table.page_number == 1).unwrap();
        let page_two = tables.iter().find(|table| table.page_number == 2).unwrap();
        assert_eq!(page_one.rows[1][0], "Pen");
        assert_eq!(page_two.rows[1][0], "Pencil");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn workbook_export_creates_readable_xlsx_package_and_respects_cancel() {
        let directory = temp_dir();
        let output = directory.join("tables.xlsx");
        let table = TablePreview {
            page_number: 2,
            table_number: 1,
            rows: vec![
                vec!["Item".into(), "Qty".into()],
                vec!["Pen".into(), "4".into()],
            ],
        };
        write_workbook(&[table.clone()], &output, &JobCancellation::default()).unwrap();
        let bytes = fs::read(&output).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        assert!(bytes.len() > 100);
        let cancelled = JobCancellation::default();
        cancelled.cancel();
        assert!(
            write_workbook(&[table], &directory.join("cancel.xlsx"), &cancelled)
                .unwrap_err()
                .contains("cancelled")
        );
        assert!(!directory.join("cancel.xlsx").exists());
        let _ = fs::remove_dir_all(directory);
    }
}
