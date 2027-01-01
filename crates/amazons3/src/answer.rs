//! The answers of Amazon S3's REST API read into plain values (AWS's API reference,
//! *ListBuckets*, *ListObjectsV2* and *Error responses*): the bucket listing
//! (`ListAllMyBucketsResult`: `Buckets/Bucket` with `Name`, `CreationDate`, `BucketRegion`, and a
//! `ContinuationToken`), one page of a bucket's objects (`ListBucketResult`: `Contents` with
//! `Key`, `LastModified`, `Size`, `StorageClass`; `CommonPrefixes/Prefix`; `IsTruncated` and
//! `NextContinuationToken`), and the error body (`Error` with `Code`, `Message`, `Region`,
//! `Endpoint`). Elements are matched by local name, so the S3 namespace may be there or not.
//!
//! The readers take untrusted bytes: no DTD, a node cap, an item cap; a body that is not what is
//! expected is an `Err`, never a panic. Dates stay text here ([`iso_date`] reads them).
//!
//! Role: read response

use bicraft_data::connect::RemoteValue;

/// Most XML nodes of one answer read (a page lists at most 1000 objects, ListBuckets 10 000
/// buckets).
const MAX_NODES: u32 = 1 << 20;

/// A bucket of a ListBuckets answer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bucket {
    pub name: String,
    /// `BucketRegion`, when the answer gives it.
    pub region: Option<String>,
    /// `CreationDate`, ISO 8601 text.
    pub created: Option<String>,
}

/// An object of a ListObjectsV2 page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Object {
    /// The whole key (`2026/sales.csv`).
    pub key: String,
    pub size: Option<i64>,
    /// `LastModified`, ISO 8601 text.
    pub modified: Option<String>,
    pub storage_class: Option<String>,
}

/// One page of a bucket listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buckets {
    pub items: Vec<Bucket>,
    /// The `ContinuationToken` of the next page.
    pub next: Option<String>,
}

/// One page of a ListObjectsV2 listing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Objects {
    pub objects: Vec<Object>,
    /// The `CommonPrefixes` (folders, with their trailing delimiter).
    pub prefixes: Vec<String>,
    /// The `NextContinuationToken`, given when `IsTruncated` is true.
    pub next: Option<String>,
}

/// The parts of an S3 error body BIcraft shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct S3Error {
    pub code: String,
    pub message: String,
    /// `Region` (an error of a request signed for the wrong region).
    pub region: Option<String>,
    /// `Endpoint` (a `PermanentRedirect`).
    pub endpoint: Option<String>,
}

fn utf8(body: &[u8]) -> Result<&str, String> {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    std::str::from_utf8(body).map_err(|_| "the answer is not UTF-8 text".to_string())
}

fn document(text: &str) -> Result<roxmltree::Document<'_>, String> {
    if !bicraft_opc::xml_fits(text) {
        return Err("the answer has too many XML attributes or namespaces".into());
    }
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..roxmltree::ParsingOptions::default()
    };
    roxmltree::Document::parse_with_options(text, opts).map_err(|e| format!("the answer is not XML: {e}"))
}

fn children<'a, 'i>(
    n: roxmltree::Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &'static str) -> Option<roxmltree::Node<'a, 'i>> {
    children(n, name).next()
}

/// The text of the child `name`, as written (keys keep their spaces).
fn raw_text(n: roxmltree::Node<'_, '_>, name: &'static str) -> Option<String> {
    child(n, name).map(|c| c.text().unwrap_or("").to_string())
}

/// The trimmed, non-empty text of the child `name`.
fn child_text(n: roxmltree::Node<'_, '_>, name: &'static str) -> Option<String> {
    raw_text(n, name)
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn root<'a, 'i>(doc: &'a roxmltree::Document<'i>, want: &str) -> Result<roxmltree::Node<'a, 'i>, String> {
    let r = doc.root_element();
    if r.tag_name().name() != want {
        return Err(format!(
            "the answer is not a listing (its root is `{}`)",
            r.tag_name().name().chars().take(64).collect::<String>()
        ));
    }
    Ok(r)
}

fn too_many(max: usize) -> String {
    format!("the listing has more than {max} items")
}

/// A ListBuckets answer, at most `max_items` buckets.
pub fn read_buckets(body: &[u8], max_items: usize) -> Result<Buckets, String> {
    let text = utf8(body)?;
    let doc = document(text)?;
    let r = root(&doc, "ListAllMyBucketsResult")?;
    let mut items = Vec::new();
    for b in child(r, "Buckets")
        .into_iter()
        .flat_map(|l| children(l, "Bucket"))
    {
        let Some(name) = child_text(b, "Name") else {
            continue;
        };
        if items.len() >= max_items {
            return Err(too_many(max_items));
        }
        items.push(Bucket {
            name,
            region: child_text(b, "BucketRegion"),
            created: child_text(b, "CreationDate"),
        });
    }
    Ok(Buckets {
        items,
        next: child_text(r, "ContinuationToken"),
    })
}

/// A ListObjectsV2 page, at most `max_items` objects and folders together.
pub fn read_objects(body: &[u8], max_items: usize) -> Result<Objects, String> {
    let text = utf8(body)?;
    let doc = document(text)?;
    let r = root(&doc, "ListBucketResult")?;
    let mut out = Objects::default();
    let mut count = 0usize;
    let mut take = || {
        count = count.saturating_add(1);
        if count > max_items {
            Err(too_many(max_items))
        } else {
            Ok(())
        }
    };
    for c in children(r, "Contents") {
        let Some(key) = raw_text(c, "Key").filter(|k| !k.is_empty()) else {
            continue;
        };
        take()?;
        out.objects.push(Object {
            key,
            size: child_text(c, "Size")
                .and_then(|t| t.parse::<i64>().ok())
                .filter(|n| *n >= 0),
            modified: child_text(c, "LastModified"),
            storage_class: child_text(c, "StorageClass"),
        });
    }
    for p in children(r, "CommonPrefixes") {
        let Some(prefix) = raw_text(p, "Prefix").filter(|k| !k.is_empty()) else {
            continue;
        };
        take()?;
        out.prefixes.push(prefix);
    }
    let truncated = child_text(r, "IsTruncated").is_some_and(|t| t.eq_ignore_ascii_case("true"));
    if truncated {
        out.next = Some(
            child_text(r, "NextContinuationToken")
                .ok_or("the listing says it is truncated but gives no NextContinuationToken")?,
        );
    }
    Ok(out)
}

fn clip(t: &str) -> String {
    t.trim().chars().take(500).collect()
}

/// The code, message, region and endpoint of an S3 error body; `None` when it is not one.
pub fn read_error(body: &[u8]) -> Option<S3Error> {
    let text = utf8(body).ok()?;
    let doc = document(text).ok()?;
    let r = doc.root_element();
    if r.tag_name().name() != "Error" {
        return None;
    }
    let short = |name| child_text(r, name).map(|t| t.chars().take(200).collect::<String>());
    Some(S3Error {
        code: child_text(r, "Code").map(|t| clip(&t)).unwrap_or_default(),
        message: child_text(r, "Message").map(|t| clip(&t)).unwrap_or_default(),
        region: short("Region"),
        endpoint: short("Endpoint"),
    })
}

/// An ISO 8601 date of S3 (`2011-02-26T01:56:20.000Z`, `2024-11-14T23:32:47+00:00`) as a UTC
/// datetime, to 100 ns; null when it does not read.
pub fn iso_date(text: Option<&str>) -> RemoteValue {
    let Some(ts) = text.and_then(|t| t.trim().parse::<jiff::Timestamp>().ok()) else {
        return RemoteValue::Null;
    };
    let dt = jiff::tz::TimeZone::UTC.to_datetime(ts);
    let (Ok(month), Ok(day)) = (u8::try_from(dt.month()), u8::try_from(dt.day())) else {
        return RemoteValue::Null;
    };
    let secs = i64::from(dt.hour()) * 3600 + i64::from(dt.minute()) * 60 + i64::from(dt.second());
    let Ok(millis) = u32::try_from(secs * 1000 + i64::from(dt.millisecond())) else {
        return RemoteValue::Null;
    };
    RemoteValue::DateTime {
        year: i32::from(dt.year()),
        month,
        day,
        millis,
    }
    .finer(u16::try_from(dt.subsec_nanosecond() % 1_000_000 / 100).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings() {
        // ListObjectsV2's sample with a delimiter (AWS API reference)
        let xml = br#"<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>example-bucket</Name><Prefix></Prefix><KeyCount>2</KeyCount><MaxKeys>1000</MaxKeys><Delimiter>/</Delimiter><IsTruncated>false</IsTruncated><Contents><Key>sample.jpg</Key><LastModified>2011-02-26T01:56:20.000Z</LastModified><ETag>"bf1d737a4d46a19f3bced6905cc8b902"</ETag><Size>142863</Size><StorageClass>STANDARD</StorageClass></Contents><CommonPrefixes><Prefix>photos/</Prefix></CommonPrefixes></ListBucketResult>"#;
        let p = read_objects(xml, 10).unwrap();
        assert_eq!(p.objects.len(), 1);
        assert_eq!(p.objects[0].key, "sample.jpg");
        assert_eq!(p.objects[0].size, Some(142_863));
        assert_eq!(p.prefixes, ["photos/"]);
        assert_eq!(p.next, None);
        assert!(read_objects(xml, 1).is_err());
        // truncated without a token, a DTD, another root
        let cut = br#"<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>"#;
        assert!(read_objects(cut, 10).is_err());
        assert!(read_objects(b"<!DOCTYPE x [<!ENTITY a \"b\">]><ListBucketResult/>", 10).is_err());
        assert!(read_objects(b"<Error/>", 10).is_err());
        // ListBuckets' paginated sample
        let xml = br#"<ListAllMyBucketsResult><Buckets><Bucket><CreationDate>2024-11-14T23:32:47+00:00</CreationDate><Name>amzn-s3-demo-bucket</Name><BucketRegion>us-east-1</BucketRegion></Bucket><Bucket><CreationDate>2024-11-14T23:32:13+00:00</CreationDate><Name>amzn-s3-demo-bucket1</Name><BucketRegion>us-east-2</BucketRegion></Bucket></Buckets><Owner><ID>AIDACKCEVSQ6C2EXAMPLE</ID></Owner><ContinuationToken>eyJNYXJrZXIiOiBudWxsLCAiYm90b190cnVuY2F0ZV9hbW91bnQiOiAxfQ==</ContinuationToken></ListAllMyBucketsResult>"#;
        let b = read_buckets(xml, 10).unwrap();
        assert_eq!(b.items.len(), 2);
        assert_eq!(b.items[1].region.as_deref(), Some("us-east-2"));
        assert!(b.next.is_some());
        assert!(read_buckets(xml, 1).is_err());
    }

    #[test]
    fn errors_and_dates() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?><Error><Code>NoSuchKey</Code><Message>The resource you requested does not exist</Message><Resource>/mybucket/myfoto.jpg</Resource><RequestId>4442587FB7D0A2F9</RequestId></Error>"#;
        let e = read_error(xml).unwrap();
        assert_eq!((e.code.as_str(), e.region), ("NoSuchKey", None));
        assert_eq!(read_error(b"garbage"), None);
        assert_eq!(
            iso_date(Some("2011-02-26T01:56:20.000Z")),
            RemoteValue::DateTime {
                year: 2011,
                month: 2,
                day: 26,
                millis: 6_980_000
            }
        );
        assert!(matches!(
            iso_date(Some("2024-11-14T23:32:47+00:00")),
            RemoteValue::DateTime { year: 2024, .. }
        ));
        assert_eq!(iso_date(Some("yesterday")), RemoteValue::Null);
    }
}
