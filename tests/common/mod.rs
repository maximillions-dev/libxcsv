//! Builds synthetic workbooks in memory.

use std::io::{Cursor, Write};

use libxcsv::{Options, SharedStringsMode, Workbook};

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// A single-sheet workbook. Override only what the test is about.
pub struct Book<'a> {
    pub sheet_name: &'a str,
    pub sheet_target: &'a str,
    pub workbook_pr: &'a str,
    /// Custom number formats; cells use them through `s="<position + 1>"`.
    pub formats: &'a [&'a str],
    pub shared_strings: &'a str,
    pub rows: &'a str,
    /// The `<dimension>` element, which says where the cells are.
    pub dimension: &'a str,
}

impl Default for Book<'_> {
    fn default() -> Self {
        Self {
            sheet_name: "Sheet1",
            sheet_target: "worksheets/sheet1.xml",
            workbook_pr: "",
            formats: &[],
            shared_strings: "",
            rows: "",
            dimension: "",
        }
    }
}

impl Book<'_> {
    pub fn bytes(&self) -> Vec<u8> {
        let num_fmts: String = (self.formats.iter().enumerate())
            .map(|(i, code)| format!(r#"<numFmt numFmtId="{}" formatCode="{code}"/>"#, 164 + i))
            .collect();
        let xfs: String = (0..self.formats.len())
            .map(|i| format!(r#"<xf numFmtId="{}" applyNumberFormat="1"/>"#, 164 + i))
            .collect();
        let parts = [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#.to_string(),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                format!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="{}"/></Relationships>"#,
                    self.sheet_target
                ),
            ),
            (
                "xl/workbook.xml",
                format!(
                    r#"<workbook xmlns="{MAIN_NS}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">{}<sheets><sheet name="{}" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
                    self.workbook_pr, self.sheet_name
                ),
            ),
            (
                "xl/styles.xml",
                format!(
                    r#"<styleSheet xmlns="{MAIN_NS}"><numFmts>{num_fmts}</numFmts><cellXfs><xf numFmtId="0"/>{xfs}</cellXfs></styleSheet>"#
                ),
            ),
            ("xl/sharedStrings.xml", format!(r#"<sst xmlns="{MAIN_NS}">{}</sst>"#, self.shared_strings)),
            (
                "xl/worksheets/sheet1.xml",
                format!(
                    r#"<worksheet xmlns="{MAIN_NS}">{}<sheetData>{}</sheetData></worksheet>"#,
                    self.dimension, self.rows
                ),
            ),
        ];

        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in parts {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// Converts with both shared-string modes, which must always agree.
    pub fn csv(&self) -> String {
        let export = |shared_strings| {
            let options = Options {
                shared_strings,
                ..Options::default()
            };
            let mut out = Vec::new();
            Workbook::open_with(Cursor::new(self.bytes()), options)
                .unwrap()
                .export_sheet(0, &mut out)
                .unwrap();
            String::from_utf8(out).unwrap()
        };
        let csv = export(SharedStringsMode::InMemory);
        assert_eq!(csv, export(SharedStringsMode::Streaming));
        csv
    }
}
