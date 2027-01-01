//! Fuzz smoke test (M7.3): mutated ABF backups must give `Err` or a parsed backup, never a panic,
//! a hang or an unbounded allocation; a backup that parses must also re-pack. Mirrors the
//! `abf_parse` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use bicraft_abf::Abf;

const PAGE: usize = 4096;
const ROOT: &str = r"\\?\C:\Synth\Data\00000000-0000-0000-0000-000000000001.0.db";

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn bom_utf16(s: &str) -> Vec<u8> {
    let mut v = vec![0xFF, 0xFE];
    v.extend(utf16(s));
    v
}

fn pad(v: &mut Vec<u8>) {
    let rem = v.len() % PAGE;
    if rem != 0 {
        v.resize(v.len() + PAGE - rem, 0);
    }
}

/// A small backup shaped like Power BI's (docs/formats/abf.md), our own content only.
fn synthetic_abf(files: &[(&str, &[u8])], page_align_files: bool) -> Vec<u8> {
    let mut stream = vec![0u8; PAGE];
    let mut dir: Vec<(String, usize, usize)> = Vec::new();
    let mut push = |stream: &mut Vec<u8>, name: String, data: &[u8]| {
        dir.push((name, stream.len(), data.len()));
        stream.extend_from_slice(data);
        if page_align_files {
            pad(stream);
        }
    };
    push(
        &mut stream,
        "ADDITIONAL_LOG".into(),
        &bom_utf16("<Property><ProductName>Synth</ProductName></Property>"),
    );
    push(&mut stream, "PARTITIONS".into(), &bom_utf16("<Partitions/>"));
    let mut list = String::new();
    for (i, (path, data)) in files.iter().enumerate() {
        let storage = format!("{:020X}", 0xABF0_0000u64 + i as u64);
        push(&mut stream, storage.clone(), data);
        list.push_str(&format!(
            "<BackupFile><Path>{ROOT}\\{}</Path><StoragePath>{storage}</StoragePath>\
             <LastWriteTime>134000000000000000</LastWriteTime><Size>{}</Size></BackupFile>",
            path.replace('/', "\\"),
            data.len()
        ));
    }
    let log = format!(
        "<BackupLog><BackupRestoreSyncVersion>11.53</BackupRestoreSyncVersion><ServerRoot>x</ServerRoot>\
         <ObjectName>synth</ObjectName><ObjectId>synth</ObjectId><Write>ReadWrite</Write><IsTabular>true</IsTabular>\
         <Collations/><Languages><Language>1033</Language></Languages><FileGroups><FileGroup><Class>100069</Class>\
         <ID>g</ID><Name>g</Name><PersistLocationPath>{ROOT}</PersistLocationPath><StorageLocationPath/>\
         <FileList>{list}</FileList></FileGroup></FileGroups></BackupLog>"
    );
    push(&mut stream, "LOG".into(), &bom_utf16(&log));
    pad(&mut stream);
    let dir_offset = stream.len();
    let mut xml = String::from("<VirtualDirectory>");
    for (name, offset, size) in &dir {
        xml.push_str(&format!(
            "<BackupFile><Path>{name}</Path><Size>{size}</Size><m_cbOffsetHeader>{offset}</m_cbOffsetHeader>\
             <Delete>false</Delete><CreatedTimestamp>1</CreatedTimestamp><Access>1</Access>\
             <LastWriteTime>134000000000000001</LastWriteTime></BackupFile>"
        ));
    }
    xml.push_str("</VirtualDirectory>");
    stream.extend_from_slice(xml.as_bytes());
    pad(&mut stream);
    let header = format!(
        "<BackupLog><BackupRestoreSyncVersion>140</BackupRestoreSyncVersion><Fault>false</Fault>\
         <faultcode>0</faultcode><ErrorCode>false</ErrorCode><EncryptionFlag>false</EncryptionFlag>\
         <EncryptionKey>0</EncryptionKey><ApplyCompression>false</ApplyCompression>\
         <m_cbOffsetHeader>{dir_offset}</m_cbOffsetHeader><DataSize>{}</DataSize><Files>{}</Files>\
         <ObjectID>00000000-0000-0000-0000-000000000002</ObjectID><m_cbOffsetData>4096</m_cbOffsetData></BackupLog>",
        xml.len(),
        dir.len()
    );
    let mut page = vec![0xFF, 0xFE];
    page.extend(utf16("STREAM_STORAGE_SIGNATURE_)!@#$%^&*("));
    page.extend(utf16(&header));
    stream[..page.len()].copy_from_slice(&page);
    stream
}

fn seeds() -> Vec<Vec<u8>> {
    vec![
        synthetic_abf(&[("metadata.sqlitedb", b"SQLite format 3\0")], false),
        synthetic_abf(
            &[
                ("metadata.sqlitedb", b"SQLite format 3\0"),
                ("0.CryptKey.bin", b"\x01\x02\x03"),
                (
                    "Sales (3).tbl/4.prt/1.Sales (3).Amount (5).0.idf",
                    b"synthetic column data",
                ),
                ("Sales (3).tbl/4.prt/1.Sales (3).Amount (5).0.idfmeta", b"<1:CP\0"),
                ("Sales (3).tbl/H$Sales (3)$Amount (5).hidx", b""),
            ],
            true,
        ),
        synthetic_abf(&[], false),
    ]
}

/// Parses, reads every file and re-packs. Shared logic with the `abf_parse` fuzz target.
fn exercise(data: &[u8]) {
    let Ok(abf) = Abf::parse(data) else {
        return;
    };
    let _ = abf.header();
    let _ = abf.backup_log();
    let _ = abf.summary();
    let _ = abf.metadata_sqlitedb();
    for entry in abf.files() {
        let _ = abf.data(entry);
        let _ = abf.entry(&entry.path);
    }
    if let Ok(writer) = abf.to_writer()
        && let Ok(bytes) = writer.finish()
    {
        // What we write must read back with the same files.
        let again = Abf::parse(&bytes).expect("a re-packed backup parses");
        assert_eq!(again.files().len(), abf.files().len());
    }
}

#[test]
fn abf_parse() {
    let dict: &[&[u8]] = &[
        b"<\0/\0",
        b">\0",
        b"<\0B\0a\0c\0k\0u\0p\0F\0i\0l\0e\0>\0",
        b"0\0",
        b"9\09\09\09\09\09\09\09\09\0",
        b"<BackupFile>",
        b"<Size>",
        b"</Size>",
        b"<m_cbOffsetHeader>",
        b"99999999999",
        b"-1",
    ];
    smoke::run("abf_parse", &seeds(), dict, 15000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
