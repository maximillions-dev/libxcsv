//! What the CSV must contain for workbooks as Excel, LibreOffice, openpyxl and
//! friends write them. Every workbook here is synthetic and built in memory.
//!
//! The expected output is what `qsv excel` writes; `qsv_parity.rs` checks that.

mod common;

use std::io::Cursor;

use common::Book;
use libxcsv::Workbook;

fn rows_to_csv(rows: &str) -> String {
    Book {
        rows,
        ..Book::default()
    }
    .csv()
}

/// The CSV of one numeric cell with the given number format, below a header.
fn formatted(format: &str, value: &str) -> String {
    let rows = format!(
        r#"<row r="1"><c r="A1"><v>9</v></c></row><row r="2"><c r="A2" s="1"><v>{value}</v></c></row>"#
    );
    let csv = Book {
        formats: &[format],
        rows: &rows,
        ..Book::default()
    }
    .csv();
    csv.strip_prefix("9\n")
        .unwrap()
        .trim_end_matches('\n')
        .to_string()
}

/// The CSV of one numeric cell without a number format.
fn number(value: &str) -> String {
    formatted("General", value)
}

// --- formulas ---------------------------------------------------------------

#[test]
fn formula_text_is_not_part_of_the_value() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>C2+D2+E2</f><v>1119.43</v></c></row>"#,
    );
    assert_eq!(csv, "2,1119.43\n");
}

#[test]
fn formula_results_keep_their_type() {
    let csv = Book {
        formats: &["yyyy\\-mm\\-dd"],
        rows: r#"<row r="1"><c r="A1"><v>9</v></c></row><row r="2">
            <c r="A2" t="str"><f>TEXT(B2,"mmmm")</f><v>March</v></c>
            <c r="B2" t="b"><f>A1=A1</f><v>1</v></c>
            <c r="C2" t="e"><f>NA()</f><v>#N/A</v></c>
            <c r="D2" s="1"><f>TODAY()</f><v>44927</v></c>
        </row>"#,
        ..Book::default()
    }
    .csv();
    assert_eq!(csv, "9,,,\nMarch,true,#N/A,2023-01-01\n");
}

#[test]
fn formulas_without_a_cached_result_are_empty() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1"><v>9</v></c></row>
           <row r="2"><c r="A2"><f>B2*2</f></c><c r="B2"><f>C2</f><v></v></c><c r="C2"><v>3</v></c></row>"#,
    );
    assert_eq!(csv, "9,,\n,,3\n");
}

#[test]
fn shared_and_array_formulas_only_give_their_value() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1"><f t="shared" ref="A1:A2" si="0">B1*2</f><v>4</v></c></row>
           <row r="2"><c r="A2"><f t="shared" si="0"/><v>6</v></c></row>
           <row r="3"><c r="A3"><f t="array" ref="A3">SUM(B1:B2)</f><v>10</v></c></row>"#,
    );
    assert_eq!(csv, "4\n6\n10\n");
}

// --- text -------------------------------------------------------------------

#[test]
fn indentation_inside_a_cell_is_not_part_of_the_value() {
    let csv = rows_to_csv(
        "<row r=\"1\">\n <c r=\"A1\" t=\"inlineStr\">\n  <is>\n   <t>hello</t>\n  </is>\n </c>\n</row>",
    );
    assert_eq!(csv, "hello\n");
}

#[test]
fn rich_text_is_joined_and_phonetic_hints_are_left_out() {
    let text = "<r><t>東</t></r><r><t xml:space=\"preserve\">京 </t></r><rPh sb=\"0\" eb=\"2\"><t>トウキョウ</t></rPh>";
    let csv = Book {
        shared_strings: &format!("<si>{text}</si>"),
        rows: &format!(
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="inlineStr"><is>{text}</is></c></row>"#
        ),
        ..Book::default()
    }
    .csv();
    assert_eq!(csv, "東京 ,東京 \n");
}

/// XML parsers must read a literal CRLF or CR as LF (XML 1.0, section 2.11).
#[test]
fn line_breaks_in_cells_are_line_feeds() {
    let csv = Book {
        shared_strings: "<si><t>one\r\ntwo\rthree\nfour</t></si>",
        rows: "<row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"inlineStr\"><is><t>five\r\nsix</t></is></c></row>",
        ..Book::default()
    }
    .csv();
    assert_eq!(csv, "\"one\ntwo\nthree\nfour\",\"five\nsix\"\n");
}

/// Excel writes characters XML cannot hold as `_xHHHH_`, and a literal
/// `_x000D_` as `_x005F_x000D_`.
#[test]
fn excel_character_escapes_are_decoded() {
    let text = "Unit 40,_x000D_\nno _x0041_ _x005F_x000D_ a_x00_b _xZZZZ_ snake_x_case é_x";
    let csv = Book {
        shared_strings: &format!("<si><t>{text}</t></si>"),
        rows: &format!(
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c></row>
               <row r="2"><c r="A2" t="inlineStr"><is><t>{text}</t></is></c></row>
               <row r="3"><c r="A3" t="str"><f>A1</f><v>{text}</v></c></row>"#
        ),
        ..Book::default()
    }
    .csv();
    let expected = "\"Unit 40,\r\nno A _x000D_ a_x00_b _xZZZZ_ snake_x_case é_x\"\n";
    assert_eq!(csv, expected.repeat(3));
}

/// Since quick-xml 0.38 a reference such as `&amp;` is an event of its own,
/// between two text events. Dropping it lost the character, and trimming the
/// text around it lost the spaces (tafia/quick-xml#900).
#[test]
fn entity_references_keep_the_text_around_them() {
    let text = "&amp;Foo &amp; Bar  &amp;  Baz Qux   Quux &lt;a&gt; &apos;s&apos;&amp;";
    let csv = Book {
        shared_strings: &format!("<si><t>{text}</t></si><si><r><t>{text}</t></r></si>"),
        rows: &format!(
            r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
               <row r="2"><c r="A2" t="inlineStr"><is><t>{text}</t></is></c></row>
               <row r="3"><c r="A3" t="str"><f>A1</f><v>{text}</v></c></row>"#
        ),
        ..Book::default()
    }
    .csv();
    let expected = "&Foo & Bar  &  Baz Qux   Quux <a> 's'&";
    assert_eq!(
        csv,
        format!("{expected},{expected}\n{expected},\n{expected},\n")
    );
}

#[test]
fn quotes_from_references_are_quoted_in_the_csv() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>say &quot;hi&quot;, then &#34;bye&#x22;</t></is></c></row>"#,
    );
    assert_eq!(csv, "\"say \"\"hi\"\", then \"\"bye\"\"\"\n");
}

/// A character reference is not a literal line break, so `&#13;` stays a
/// carriage return. An Excel escape spelled with a reference is still one.
#[test]
fn character_references_are_resolved() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>&#65;&#x42;C &#x1F600; a&#13;&#10;b _x&#48;041_</t></is></c></row>"#,
    );
    assert_eq!(csv, "\"ABC 😀 a\r\nb A\"\n");
}

// --- numbers ----------------------------------------------------------------

/// Excel stores 17 digits. The shortest text for the same f64 is what people typed.
#[test]
fn numbers_use_their_shortest_exact_form() {
    for (stored, expected) in [
        ("280.02999999999997", "280.03"),
        ("5.8151000000000001E-2", "0.058151"),
        ("1.0000000000000001E-5", "0.00001"),
        ("9.9E-6", "9.9e-6"),
        ("1.5E-10", "1.5e-10"),
        ("1.5E17", "150000000000000000"),
        ("1E+20", "1e+20"),
        ("1.5E+25", "1.5e+25"),
        // Exactly halfway between ...062 and ...063.
        ("546.44000244140625", "546.4400024414062"),
        ("-0", "0"),
        ("007", "7"),
        ("-20.456", "-20.456"),
        ("1.5E3", "1500"),
        ("0", "0"),
    ] {
        assert_eq!(number(stored), expected, "stored as {stored}");
    }
}

/// An f64 cannot hold these; the stored text can. Unlike qsv, which rounds them
/// (`123456789012345680`): shipping codes have 18 digits.
#[test]
fn long_integers_keep_every_digit() {
    for code in [
        "123456789012345678",
        "-9007199254740993",
        "12345678901234567890",
    ] {
        assert_eq!(number(code), code);
    }
}

// --- dates ------------------------------------------------------------------

#[test]
fn dates_have_a_time_only_when_there_is_one() {
    for (serial, expected) in [
        ("46044", "2026-01-22"),
        ("46044.5", "2026-01-22 12:00:00"),
        ("46044.333333333336", "2026-01-22 08:00:00"),
        // One float step below 08:00 must not become 07:59:59.
        ("46044.333333333299", "2026-01-22 08:00:00"),
        // 23:59:59.99999 is the next day.
        ("46044.999999999884", "2026-01-23"),
        // 12:00:00.250
        ("46044.500002893517", "2026-01-22 12:00:00.250"),
    ] {
        assert_eq!(
            formatted("yyyy\\-mm\\-dd", serial),
            expected,
            "serial {serial}"
        );
    }
}

/// Excel counts a 29 February 1900 that never existed, so serials below 60 are
/// one day later than counting back from today gives.
#[test]
fn dates_before_march_1900_match_excel() {
    for (serial, expected) in [
        ("0.375", "1899-12-31 09:00:00"),
        ("-1", "1899-12-30"),
        ("1", "1900-01-01"),
        ("59", "1900-02-28"),
        ("61", "1900-03-01"),
    ] {
        assert_eq!(formatted("d/m/yyyy", serial), expected, "serial {serial}");
    }
}

#[test]
fn the_1904_date_system_is_respected() {
    let csv = Book {
        workbook_pr: r#"<workbookPr date1904="1"/>"#,
        formats: &["yyyy-mm-dd"],
        rows: r#"<row r="1"><c r="A1"><v>9</v></c></row>
                 <row r="2"><c r="A2" s="1"><v>0</v></c><c r="B2" s="1"><v>44582</v></c></row>"#,
        ..Book::default()
    }
    .csv();
    assert_eq!(csv, "9,\n1904-01-01,2026-01-22\n");
}

#[test]
fn number_formats_with_date_letters_are_not_dates() {
    for format in [
        "0.00;[Red]-0.00",
        "0 &quot;days&quot;",
        "0\\ \\k\\m",
        "0.0_d",
        // Only the first section counts.
        "0;d",
        // Quoted text ends the search, as in qsv.
        "&quot;week &quot;dd-mm",
        "General",
        "[hm]",
        "[$USD] 0.00",
        "&quot;$&quot;#,##0_);[Red]\\(&quot;$&quot;#,##0\\)",
    ] {
        assert_eq!(formatted(format, "46044.5"), "46044.5", "format {format}");
    }
}

#[test]
fn custom_date_and_time_formats_are_dates() {
    for format in [
        "yyyy\\-mm\\-dd\\ h:mm:ss",
        "mm/dd/yy;@",
        "dd/mm\\ hh:mm\\ ddd",
        "[$-413]d\\ mmmm\\ yyyy",
        "[Red]dd-mm-yyyy",
        "hh",
        "d [h]:mm",
        "h AM/PM",
        "mm:ss.0",
    ] {
        assert_eq!(
            formatted(format, "46044.5"),
            "2026-01-22 12:00:00",
            "format {format}"
        );
    }
}

/// `[h]:mm` counts on past 24 hours: an amount of time, not a moment.
#[test]
fn elapsed_time_is_a_duration() {
    for (format, value, expected) in [
        ("[h]:mm", "1.5", "PT129600S"),
        ("[hh]:mm:ss;@", "0.25", "PT21600S"),
        ("[Red][mm]:ss", "0", "P0D"),
        ("[s]", "0.5000001", "PT43200.009S"),
        ("[H]:MM", "-1", "-PT86400S"),
    ] {
        assert_eq!(formatted(format, value), expected, "format {format}");
    }
}

/// The first row is the header. Its numbers are written without their format.
#[test]
fn dates_in_the_header_row_stay_numbers() {
    let csv = Book {
        formats: &["yyyy-mm-dd", "[h]:mm"],
        rows: r#"<row r="1"><c r="A1" s="0"/></row>
                 <row r="3"><c r="A3" s="1"><v>46044</v></c><c r="B3" s="2"><v>0.5</v></c><c r="C3"><v>1E-7</v></c></row>
                 <row r="4"><c r="A4" s="1"><v>46044</v></c><c r="B4" s="2"><v>0.5</v></c><c r="C4"><v>1E-7</v></c></row>"#,
        ..Book::default()
    }
    .csv();
    assert_eq!(csv, "46044,0.5,0.0000001\n2026-01-22,PT43200S,1e-7\n");
}

// --- booleans and errors ----------------------------------------------------

#[test]
fn booleans_are_lowercase() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1" t="b"><v>1</v></c><c r="B1" t="b"><v>0</v></c>
           <c r="C1" t="b"><v>true</v></c><c r="D1" t="b"><v>false</v></c></row>"#,
    );
    assert_eq!(csv, "true,false,true,false\n");
}

#[test]
fn errors_are_written_as_excel_shows_them() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1" t="e"><v>#DIV/0!</v></c><c r="B1" t="e"><v>#SPILL!</v></c></row>"#,
    );
    assert_eq!(csv, "#DIV/0!,#SPILL!\n");
}

// --- rows and columns -------------------------------------------------------

#[test]
fn blank_rows_around_the_data_are_left_out() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1" s="0"/></row>
           <row r="4"><c r="A4"><v>1</v></c><c r="B4"><v>2</v></c></row>
           <row r="5"><c r="A5"><v>3</v></c><c r="B5"><v>4</v></c></row>
           <row r="6"><c r="A6"><v></v></c><c r="B6" s="0"/></row>
           <row r="1048576"><c r="A1048576" s="0"/></row>"#,
    );
    assert_eq!(csv, "1,2\n3,4\n");
}

/// Rows below a gap must stay where they are.
#[test]
fn blank_rows_between_data_are_kept() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row>
           <row r="2"><c r="A2" s="0"></c></row>
           <row r="4"><c r="B4"><v>3</v></c></row>"#,
    );
    assert_eq!(csv, "1,2\n,\n,\n,3\n");
}

#[test]
fn a_sheet_without_values_gives_an_empty_csv() {
    assert_eq!(rows_to_csv(r#"<row r="3"><c r="B3" s="0"></c></row>"#), "");
    assert_eq!(rows_to_csv(""), "");
}

#[test]
fn blank_columns_around_the_data_are_left_out() {
    let csv = rows_to_csv(
        r#"<row r="1"><c r="A1" s="0"/><c r="B1"><v>1</v></c><c r="C1"><v>2</v></c><c r="Z1" s="0"/></row>
           <row r="2"><c r="B2"><v>3</v></c></row>"#,
    );
    assert_eq!(csv, "1,2\n3,\n");
}

/// The widest row decides, wherever it is and whatever `<dimension>` claims.
#[test]
fn every_row_has_the_same_number_of_fields() {
    let rows = r#"<row r="1"><c r="B1"><v>1</v></c></row>
                  <row r="2"><c r="D2"><v>2</v></c></row>
                  <row r="3"><c r="A3"><v>3</v></c></row>"#;
    for dimension in [
        "",
        r#"<dimension ref="A1:D3"/>"#,
        r#"<dimension ref="A1:XFD1048576"/>"#,
        // Streaming writers such as Apache POI's write this for any sheet.
        r#"<dimension ref="A1"/>"#,
        r#"<dimension ref="B1:B1"/>"#,
        r#"<dimension ref="nonsense"/>"#,
    ] {
        let csv = Book {
            dimension,
            rows,
            ..Book::default()
        }
        .csv();
        assert_eq!(csv, ",1,,\n,,,2\n3,,,\n", "dimension {dimension}");
    }
}

/// An empty text is a value; a cell with only a format or formula is not.
#[test]
fn empty_texts_count_as_data() {
    let csv = Book {
        shared_strings: "<si><t></t></si>",
        rows: r#"<row r="2"><c r="A2" t="s"><v>0</v></c><c r="B2"><v>1</v></c></row>
                 <row r="3"><c r="C3" t="str"><f>""</f><v></v></c><c r="D3" t="str"><f>""</f></c></row>
                 <row r="4"><c r="A4" t="inlineStr"><is><t/></is></c><c r="E4" t="s"><v></v></c></row>
                 <row r="5"><c r="A5" t="b"><v/></c><c r="B5" t="e"></c><c r="F5" t="inlineStr"/></row>"#,
        ..Book::default()
    }
    .csv();
    assert_eq!(csv, ",1,\n,,\n,,\n");
}

// --- workbook ---------------------------------------------------------------

/// openpyxl writes targets from the package root, Excel relative to `xl/`.
#[test]
fn sheet_targets_may_be_absolute() {
    for sheet_target in [
        "/xl/worksheets/sheet1.xml",
        "worksheets/sheet1.xml",
        "./worksheets/sheet1.xml",
    ] {
        let rows = r#"<row r="1"><c r="A1"><v>1</v></c></row>"#;
        let book = Book {
            sheet_target,
            rows,
            ..Book::default()
        };
        assert_eq!(book.csv(), "1\n", "target {sheet_target}");
    }
}

#[test]
fn sheet_names_are_unescaped() {
    let book = Book {
        sheet_name: "Q1 &amp; Q2 &lt;draft&gt;",
        ..Book::default()
    };
    let workbook = Workbook::open(Cursor::new(book.bytes())).unwrap();
    assert_eq!(workbook.sheets()[0].name, "Q1 & Q2 <draft>");
}

/// References are optional; a blank cell still takes up its column.
#[test]
fn cells_without_references_keep_their_column() {
    let csv = rows_to_csv(
        r#"<row><c><v>1</v></c><c s="0"/><c><v>3</v></c></row><row/><row><c><v>4</v></c></row>"#,
    );
    assert_eq!(csv, "1,,3\n,,\n4,,\n");
}
