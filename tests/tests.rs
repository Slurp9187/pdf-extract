use log::info;
use pdf_extract::extract_text;
use test_log::test;
// Shorthand for creating ExpectedText
// example: expected!("atomic.pdf", "Atomic Data");
macro_rules! expected {
    ($filename:expr, $text:expr) => {
        ExpectedText {
            filename: $filename,
            text: $text,
        }
    };
}

// Use the macro to create a list of ExpectedText
// and then check if the text is correctly extracted
#[test]
fn extract_expected_text() {
    let docs = vec![expected!("documents_stack.pdf.link", "mouse button until")];
    for doc in docs {
        doc.test();
    }
}

#[test]
// iterate over all docs in the `tests/docs` directory, don't crash
fn extract_all_docs() {
    let docs = std::fs::read_dir("tests/docs").unwrap();
    for doc in docs {
        let doc = doc.unwrap();
        let path = doc.path();
        let filename = path.file_name().unwrap().to_string_lossy();
        expected!(&filename, "").test();
    }
}

// data structure to make it easy to check if certain files are correctly parsed
// e.g. ExpectedText { filename: "atomic.pdf", text: "Atomic Data" }
#[derive(Debug, PartialEq)]
struct ExpectedText<'a> {
    filename: &'a str,
    text: &'a str,
}

impl ExpectedText<'_> {
    /// Opens the `filename` from `tests/docs`, extracts the text and checks if it contains `text`
    /// If the file ends with `_link`, it will download the file from the url in the file to the `tests/docs_cache` directory
    fn test(self) {
        let ExpectedText { filename, text } = self;
        let file_path = if filename.ends_with(".pdf.link") {
            let docs_cache = "tests/docs_cache";
            if !std::path::Path::new(docs_cache).exists() {
                // This might race with exists test above, but that's fine
                if let Err(e) = std::fs::create_dir(docs_cache) {
                    if e.kind() != std::io::ErrorKind::AlreadyExists {
                        panic!("Failed to create directory {}, {}", docs_cache, e);
                    }
                } 
            }
            let file_path = format!("{}/{}", docs_cache, filename.replace(".link", ""));
            if std::path::Path::new(&file_path).exists() {
                file_path
            } else {
                let url = std::fs::read_to_string(format!("tests/docs/{}", filename)).unwrap();
                let resp = ureq::get(&url).call().unwrap();
                let mut file = std::fs::File::create(&file_path).unwrap();
                std::io::copy(&mut resp.into_reader(), &mut file).unwrap();
                file_path
            }
        } else {
            format!("tests/docs/{}", filename)
        };
        let out = extract_text(file_path)
            .unwrap_or_else(|e| panic!("Failed to extract text from {}, {}", filename, e));
        info!("{}", out);
        assert!(
            out.contains(text),
            "Text {} does not contain '{}'",
            filename,
            text
        );
    }
}

/// A one-page PDF that shows "AB" in `font`; its ToUnicode map, when asked
/// for, maps only <41> to "A".
fn page_showing_ab(font: lopdf::Dictionary, with_to_unicode: bool) -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Document, Object, Stream};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut font = font;
    if with_to_unicode {
        let cmap = b"/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
/CMapName /Test def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n\
1 beginbfchar\n<41> <0041>\nendbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
        let to_unicode = doc.add_object(Stream::new(dictionary! {}, cmap.to_vec()));
        font.set("ToUnicode", to_unicode);
    }
    let font_id = doc.add_object(font);
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![100.into(), 600.into()]),
            Operation::new("Tj", vec![Object::string_literal("AB")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

/// A simple font whose ToUnicode map lacks a code, with no /Encoding to fall
/// back to, reads that character as U+FFFD instead of panicking.
#[test]
fn a_code_missing_from_the_unicode_map_with_no_encoding_reads_as_unknown() {
    use lopdf::dictionary;
    let bytes = page_showing_ab(
        dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "NoEncodingFont",
        },
        true,
    );
    let text = pdf_extract::extract_text_from_mem(&bytes).expect("read, not a panic");
    assert!(text.contains("A\u{FFFD}"), "got {:?}", text);
}

/// The same for a Type3 font with no /Encoding, drawing a code outside its
/// FirstChar..LastChar widths: no panic, the unknown character is U+FFFD.
#[test]
fn a_type3_font_with_no_encoding_and_a_missing_width_reads_as_unknown() {
    use lopdf::{dictionary, Object};
    let bytes = page_showing_ab(
        dictionary! {
            "Type" => "Font",
            "Subtype" => "Type3",
            "FontMatrix" => vec![Object::Real(0.001), 0.into(), 0.into(), Object::Real(0.001), 0.into(), 0.into()],
            "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
            "CharProcs" => dictionary! {},
            "FirstChar" => 65,
            "LastChar" => 65,
            "Widths" => vec![500.into()],
        },
        true,
    );
    let text = pdf_extract::extract_text_from_mem(&bytes).expect("read, not a panic");
    assert!(text.contains("A\u{FFFD}"), "got {:?}", text);
}

/// /StandardEncoding is read through its table, and an encoding name this
/// reader does not know no longer stops the file.
#[test]
fn standard_and_unknown_encoding_names_read_without_a_panic() {
    use lopdf::dictionary;
    let standard = page_showing_ab(
        dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "NoEncodingFont",
            "Encoding" => "StandardEncoding",
        },
        false,
    );
    let text = pdf_extract::extract_text_from_mem(&standard).expect("read, not a panic");
    assert!(text.contains("AB"), "got {:?}", text);

    let unknown = page_showing_ab(
        dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "NoEncodingFont",
            "Encoding" => "NoSuchEncoding",
        },
        true,
    );
    let text = pdf_extract::extract_text_from_mem(&unknown).expect("read, not a panic");
    assert!(text.contains("A\u{FFFD}"), "got {:?}", text);
}
