//! Compares the output byte for byte with `qsv excel`. Needs a `qsv` binary, so
//! these only run when asked for:
//!
//! ```sh
//! cargo test --release --test qsv_parity -- --ignored --nocapture
//! # With your own workbooks, searched recursively:
//! XCSV_PARITY_DIR=~/Downloads cargo test --release --test qsv_parity -- --ignored --nocapture
//! ```
//!
//! `QSV` overrides which binary is used.

mod common;

use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::Book;
use libxcsv::{Options, SharedStringsMode, Workbook};

/// `None` when qsv refuses the sheet, which it also does when it is empty.
fn qsv(xlsx: &Path, sheet: &str, dir: &Path) -> Option<Vec<u8>> {
    let out = dir.join("qsv.csv");
    let _ = fs::remove_file(&out);
    let binary = std::env::var("QSV").unwrap_or_else(|_| "qsv".into());
    let result = Command::new(binary)
        .arg("excel")
        .arg(xlsx)
        .args(["--sheet", sheet, "--output"])
        .arg(&out)
        .output()
        .expect("qsv must be installed");
    result.status.success().then(|| fs::read(out).unwrap())
}

/// The first line that differs, for a readable failure.
fn first_difference(ours: &[u8], theirs: &[u8]) -> String {
    let line = |csv: &[u8], i| {
        let line = csv
            .split(|b| *b == b'\n')
            .nth(i)
            .map(String::from_utf8_lossy);
        line.map_or("<end>".into(), |l| l.chars().take(400).collect::<String>())
    };
    let i = ours
        .split(|b| *b == b'\n')
        .zip(theirs.split(|b| *b == b'\n'))
        .take_while(|(a, b)| a == b)
        .count();
    format!(
        "line {}\n  libxcsv: {}\n  qsv:     {}",
        i + 1,
        line(ours, i),
        line(theirs, i)
    )
}

/// xorshift: the same values on every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
#[ignore = "needs qsv"]
fn generated_values_and_formats() {
    let mut random = Random(0x2026_1217);
    let mut values: Vec<String> = [
        "0",
        "-0",
        "0.0",
        "1",
        "-1",
        "59",
        "60",
        "61",
        "0.5",
        "1.5",
        "-1.5",
        "46044",
        "46044.5",
        "46044.999999999",
        "1E-4",
        "1E-5",
        "9.9E-6",
        "1E+15",
        "1E+16",
        "1E+17",
        "1E+18",
        "9.2E+18",
        "9.3E+18",
        "1E+19",
        "1E+20",
        "1E+21",
        "1E+308",
        "2E-320",
        "123456789.125E10",
        "007",
        "+5",
        "280.02999999999997",
        "9007199254740992",
        " 5 ",
        "abc",
        "3000000",
        "NaN",
    ]
    .map(String::from)
    .to_vec();
    for _ in 0..1500 {
        let float = f64::from_bits(random.next());
        if float.is_finite() {
            values.push(format!("{float:e}"));
        }
        let price = (random.next() % 100_000_000) as f64 / 100.0;
        values.push(format!("{price:.17e}"));
        values.push(format!("{}", (random.next() % 80_000_000_000) as f64 / 1e6));
    }

    let mut formats: Vec<String> = [
        "General",
        "yyyy\\-mm\\-dd",
        "h:mm",
        "[h]:mm",
        "[mm]:ss",
        "0.00;[Red]-0.00",
        "0%",
        "@",
        "0 &quot;days&quot;",
        "&quot;x&quot;d",
        "d&quot;x&quot;",
        "A/P",
        "h AM/PM",
        "0;d",
        "d;0",
        "[$-413]d mmm",
        "[[h]]",
        "[h ]",
        "[hm]",
        "[h",
        "h]",
        "0_d",
        "\\d0",
        "0*d",
        "#,##0 &amp; d",
        "General d",
    ]
    .map(String::from)
    .to_vec();
    let pieces = [
        "d", "m", "Y", "h", "S", "a", "p", "/", "[", "]", "[h]", "[Red]", ";", "\\", "_", "0", "#",
        " ", "&quot;", "e", ".",
    ];
    for _ in 0..400 {
        let length = 1 + random.next() % 6;
        formats.push(
            (0..length)
                .map(|_| pieces[(random.next() % pieces.len() as u64) as usize])
                .collect(),
        );
    }

    // Every value as a header, plain, as a date and as a duration; every format once.
    let mut rows = String::new();
    let header: String = values
        .iter()
        .take(200)
        .map(|v| format!("<c s=\"2\"><v>{v}</v></c>"))
        .collect();
    rows.push_str(&format!("<row>{header}</row>"));
    for value in &values {
        // qsv reads dates as integers of milliseconds; far outside Excel's range both give up.
        let sane = value.parse::<f64>().is_ok_and(|v| v.abs() < 2_900_000.0);
        let styles = if sane { "124" } else { "1" };
        let cells: String = styles
            .chars()
            .map(|s| format!("<c s=\"{s}\"><v>{value}</v></c>"))
            .collect();
        rows.push_str(&format!("<row>{cells}</row>"));
    }
    for style in 1..=formats.len() {
        rows.push_str(&format!("<row><c s=\"{style}\"><v>1.25</v></c></row>"));
    }

    let formats: Vec<&str> = formats.iter().map(String::as_str).collect();
    let book = Book {
        formats: &formats,
        rows: &rows,
        ..Book::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let xlsx = dir.path().join("generated.xlsx");
    fs::write(&xlsx, book.bytes()).unwrap();
    let theirs = qsv(&xlsx, "Sheet1", dir.path()).expect("qsv refused the generated workbook");
    let ours = book.csv();
    assert!(
        ours.as_bytes() == theirs,
        "{}",
        first_difference(ours.as_bytes(), &theirs)
    );
}

fn find_workbooks(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            find_workbooks(&path, found);
        } else if path.extension().is_some_and(|e| e == "xlsx")
            && !entry.file_name().to_string_lossy().starts_with("~$")
        {
            found.push(path);
        }
    }
}

#[test]
#[ignore = "needs qsv and XCSV_PARITY_DIR"]
fn own_workbooks() {
    let Ok(root) = std::env::var("XCSV_PARITY_DIR") else {
        println!("XCSV_PARITY_DIR is not set, nothing to compare");
        return;
    };
    let mut workbooks = Vec::new();
    for dir in std::env::split_paths(&root) {
        find_workbooks(&dir, &mut workbooks);
    }
    workbooks.sort();

    let dir = tempfile::tempdir().unwrap();
    let (mut sheets, mut different) = (0, 0);
    for path in &workbooks {
        let options = Options {
            shared_strings: SharedStringsMode::Streaming,
            ..Options::default()
        };
        let mut workbook =
            match Workbook::open_with(BufReader::new(File::open(path).unwrap()), options) {
                Ok(workbook) => workbook,
                Err(error) => {
                    if qsv(path, "0", dir.path()).is_some() {
                        println!("{}: {error}", path.display());
                        different += 1;
                    }
                    continue;
                }
            };
        for index in 0..workbook.sheets().len() {
            let name = workbook.sheets()[index].name.clone();
            let mut ours = Vec::new();
            let result = workbook.export_sheet(index, &mut ours);
            let theirs = qsv(path, &name, dir.path());
            sheets += 1;
            // qsv refuses a whole sheet over one unknown error value; that is fine.
            if let Err(error) = result {
                println!("{} [{name}]: {error}", path.display());
                different += 1;
            } else if theirs.as_ref().is_some_and(|theirs| *theirs != ours) {
                println!(
                    "{} [{name}]: {}",
                    path.display(),
                    first_difference(&ours, &theirs.unwrap())
                );
                different += 1;
            } else if theirs.is_none() && !ours.is_empty() {
                println!(
                    "{} [{name}]: qsv refused a sheet that has data",
                    path.display()
                );
            }
        }
    }
    println!(
        "{} workbooks, {sheets} sheets, {different} different",
        workbooks.len()
    );
    assert!(!workbooks.is_empty(), "no workbooks found in {root}");
    assert_eq!(different, 0);
}
