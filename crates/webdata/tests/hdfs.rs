//! Hdfs.Files and Hdfs.Contents through bicraft's M evaluator against the in-process WebHDFS
//! name node of `bicraft_webdata::fake` (loopback only): the recursive listing, file contents
//! read only when used through the data node redirect, CSV files combined into one table, and
//! the refusals (another scheme, a file URL, a missing folder, a forbidden one).

use std::sync::Arc;

use bicraft_data::connect::Connectors;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_webdata::fake::{self, FakeHttp, Request};
use bicraft_webdata::{HdfsConnector, Settings};

fn load(m: &str) -> Result<TableData, Error> {
    let mut c = Connectors::new();
    c.push(Arc::new(HdfsConnector::new(Settings::default(), None)));
    let opts = SourceOptions {
        connectors: c,
        ..SourceOptions::default()
    };
    bicraft_data::m::load_m_with(m, &opts)
}

fn cell(v: &CellValue) -> String {
    match v {
        CellValue::Null => "null".into(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Real(x) => x.to_string(),
        CellValue::Decimal(d) => (*d as f64 / 10_000.0).to_string(),
        CellValue::Text(t) => t.clone(),
        CellValue::Bool(b) => b.to_string(),
        CellValue::DateTime(d) => format!("d{d}"),
    }
}

fn rows(t: &TableData) -> Vec<Vec<String>> {
    (0..t.row_count())
        .map(|r| {
            t.columns()
                .iter()
                .map(|c| c.values.get(r).map(cell).unwrap_or_default())
                .collect()
        })
        .collect()
}

fn reads(srv: &FakeHttp) -> Vec<String> {
    srv.seen()
        .iter()
        .map(Request::decoded)
        .filter(|t| t.contains("op=OPEN"))
        .collect()
}

#[test]
fn hdfs_files_lists_every_file_and_combines_csv_contents() {
    let srv = fake::start_hdfs().unwrap();
    let url = srv.url("/data/sales");
    let t = load(&format!(
        "Table.SelectColumns(Hdfs.Files(\"{url}\"), {{\"Name\", \"Extension\", \"Folder Path\"}})"
    ))
    .unwrap();
    let base = srv.url("");
    assert_eq!(
        rows(&t),
        [
            ["2024.csv", ".csv", &format!("{base}/data/sales/")],
            ["2025.csv", ".csv", &format!("{base}/data/sales/")],
            ["old.csv", ".csv", &format!("{base}/data/sales/archive/")],
        ]
        .map(|r| r.map(str::to_string))
    );
    // listing the files read no content; each folder was listed through WebHDFS
    assert!(reads(&srv).is_empty());
    assert!(
        srv.seen()
            .iter()
            .any(|r| r.decoded() == "/webhdfs/v1/data/sales/archive?op=LISTSTATUS")
    );
    // the CSV files combined, each read through the name node's redirect to the data node
    let t = load(&format!(
        "let Source = Hdfs.Files(\"{url}\"), \
         Tables = Table.AddColumn(Source, \"T\", each Table.PromoteHeaders(Csv.Document([Content]))), \
         Combined = Table.Combine(Tables[T]) in Combined"
    ))
    .unwrap();
    assert_eq!(
        rows(&t),
        [["North", "10"], ["South", "20"], ["East", "30"], ["West", "5"]].map(|r| r.map(str::to_string))
    );
    let seen: Vec<String> = srv.seen().iter().map(Request::decoded).collect();
    assert!(
        seen.iter()
            .any(|t| t.starts_with("/datanode/webhdfs/v1/data/sales/archive/old.csv?op=OPEN")),
        "{seen:?}"
    );
}

#[test]
fn hdfs_contents_navigates_folders_with_dates_and_sizes() {
    let srv = fake::start_hdfs().unwrap();
    let url = srv.url("/data");
    let t = load(&format!(
        "let Source = Hdfs.Contents(\"{url}\"), \
         Sales = Source{{[Name = \"sales\"]}}[Content] in \
         Table.SelectColumns(Table.AddColumn(Sales, \"Size\", each [Attributes][Size]), \
         {{\"Name\", \"Date modified\", \"Date created\", \"Size\"}})"
    ))
    .unwrap();
    // folders first; 2024-01-01T00:00:00Z as an OLE date (45292), no creation time, no size for
    // a folder
    assert_eq!(
        rows(&t),
        [
            ["archive", "d45292", "null", "null"],
            ["2024.csv", "d45292", "null", "35"],
            ["2025.csv", "d45292", "null", "24"],
        ]
        .map(|r| r.map(str::to_string))
    );
}

#[test]
fn hdfs_refusals_are_errors_with_their_reason() {
    let srv = fake::start_hdfs().unwrap();
    let err = |m: String| load(&m).map(|_| ()).unwrap_err().to_string();
    // a read redirected to another scheme is not followed
    let e = err(format!(
        "Table.PromoteHeaders(Csv.Document(Hdfs.Files(\"{}\"){{[Name = \"elsewhere.csv\"]}}[Content]))",
        srv.url("/data")
    ));
    assert!(e.contains("another scheme"), "{e}");
    assert!(
        !srv.seen()
            .iter()
            .any(|r| r.decoded().starts_with("/datanode/webhdfs/v1/data/elsewhere.csv"))
    );
    // a file is not a folder, a missing folder and a forbidden one say so
    let e = err(format!("Hdfs.Files(\"{}\")", srv.url("/data/notes.txt")));
    assert!(e.contains("names a file"), "{e}");
    let e = err(format!("Hdfs.Files(\"{}\")", srv.url("/nothing")));
    assert!(e.contains("FileNotFoundException"), "{e}");
    let e = err(format!("Hdfs.Contents(\"{}\")", srv.url("/forbidden")));
    assert!(e.contains("403") && e.contains("Kerberos"), "{e}");
    // an hdfs:// URL is refused before any request
    let before = srv.seen().len();
    let e = err("Hdfs.Files(\"hdfs://nn:8020/data\")".to_string());
    assert!(e.contains("WebHDFS"), "{e}");
    assert_eq!(srv.seen().len(), before);
}

/// A folder's listing loads as it is: the contents and the attributes are left out, unread.
#[test]
fn a_listing_loads_without_its_contents() {
    let srv = fake::start_hdfs().unwrap();
    let t = load(&format!("Hdfs.Files(\"{}\")", srv.url("/data/sales"))).unwrap();
    assert_eq!(t.row_count(), 3);
    let mut left: Vec<&str> = t.left_out().iter().map(String::as_str).collect();
    left.sort_unstable();
    assert_eq!(left, ["Attributes", "Content"]);
    assert!(reads(&srv).is_empty());
}

/// A file is read whatever its name holds: its own `%` is no escape.
#[test]
fn a_file_with_a_percent_sign_in_its_name_is_read() {
    let srv = fake::start_hdfs().unwrap();
    let t = load(&format!(
        "Table.PromoteHeaders(Csv.Document(Hdfs.Files(\"{}\"){{0}}[Content]))",
        srv.url("/odd")
    ))
    .unwrap();
    assert_eq!(rows(&t), [["North", "7"]].map(|r| r.map(str::to_string)));
}

/// The files `oracles/real-servers/hdfs.sh` puts on a real name node, only when `BICRAFT_HDFS_TEST_URL` names their folder.
#[test]
fn files_of_a_real_name_node_are_listed_and_read() {
    let Ok(url) = std::env::var("BICRAFT_HDFS_TEST_URL") else {
        eprintln!("note: BICRAFT_HDFS_TEST_URL is unset; skipped");
        return;
    };
    let listed = load(&format!(
        "Table.Sort(Table.AddColumn(Table.SelectColumns(Hdfs.Files(\"{url}\"), {{\"Name\", \"Folder Path\", \"Attributes\"}}), \
         \"Size\", each [Attributes][Size], Int64.Type)[[Name], [Folder Path], [Size]], \"Name\")"
    ))
    .unwrap();
    let folder = format!("{url}/2026 été/");
    let old = format!("{folder}old/");
    assert_eq!(
        rows(&listed),
        [
            ["a+b 100%.csv", folder.as_str(), "24"],
            ["c#d.csv", old.as_str(), "15"],
            ["empty.csv", folder.as_str(), "0"],
        ]
        .map(|r| r.map(str::to_string))
    );
    let read = load(&format!(
        "Table.Sort(Table.Combine(List.Transform(Table.SelectRows(Hdfs.Files(\"{url}\"), each [Name] <> \"empty.csv\")[Content], \
         each Table.PromoteHeaders(Csv.Document(_, [Encoding=65001])))), \"id\")"
    ))
    .unwrap();
    assert_eq!(
        rows(&read),
        [["1", "Paris"], ["2", "Évry"], ["3", "Lyon"]].map(|r| r.map(str::to_string))
    );
    let inside = load(&format!(
        "Table.SelectColumns(Hdfs.Contents(\"{url}\"){{[Name=\"2026 été\"]}}[Content], {{\"Name\"}})"
    ))
    .unwrap();
    assert_eq!(inside.row_count(), 3);
}
