//! Fuzz smoke test: mutated Amazon S3 answers (the XML of ListBuckets and ListObjectsV2, error
//! bodies) must give `Err` or items, never a panic, a hang or an unbounded allocation. Mirrors the
//! `amazons3_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The readers over one input (shared logic with the fuzz target), at most 10 000 items.
fn exercise(data: &[u8]) {
    let _ = bicraft_amazons3::read_buckets(data, 10_000);
    let _ = bicraft_amazons3::read_objects(data, 10_000);
    let _ = bicraft_amazons3::read_error(data);
}

const BUCKETS: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?><ListAllMyBucketsResult><Buckets><Bucket><CreationDate>2026-12-13T08:00:00+00:00</CreationDate><Name>sales</Name><BucketRegion>eu-west-1</BucketRegion></Bucket><Bucket><Name>logs</Name></Bucket></Buckets><Owner><ID>owner</ID></Owner><ContinuationToken>2</ContinuationToken></ListAllMyBucketsResult>"#;
const OBJECTS: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>sales</Name><Prefix>2026/</Prefix><KeyCount>2</KeyCount><MaxKeys>1000</MaxKeys><Delimiter>/</Delimiter><IsTruncated>true</IsTruncated><Contents><Key>2026/a.csv</Key><LastModified>2026-12-14T09:30:05.000Z</LastModified><ETag>"0x1"</ETag><Size>31</Size><StorageClass>STANDARD</StorageClass></Contents><CommonPrefixes><Prefix>2026/eu/</Prefix></CommonPrefixes><NextContinuationToken>1</NextContinuationToken></ListBucketResult>"#;
const ERROR: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?><Error><Code>AuthorizationHeaderMalformed</Code><Message>The authorization header is malformed.</Message><Region>eu-west-1</Region><Endpoint>sales.s3.eu-west-1.amazonaws.com</Endpoint><RequestId>1</RequestId></Error>"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![BUCKETS.to_vec(), OBJECTS.to_vec(), ERROR.to_vec()]
}

#[test]
fn amazons3_answers() {
    let seeds = seeds();
    let b = bicraft_amazons3::read_buckets(&seeds[0], 10_000).unwrap();
    assert_eq!((b.items.len(), b.next.as_deref()), (2, Some("2")));
    let o = bicraft_amazons3::read_objects(&seeds[1], 10_000).unwrap();
    assert_eq!(
        (o.objects.len(), o.prefixes.len(), o.next.as_deref()),
        (1, 1, Some("1"))
    );
    assert!(bicraft_amazons3::read_objects(&seeds[1], 1).is_err());
    assert_eq!(
        bicraft_amazons3::read_error(&seeds[2]).unwrap().region.as_deref(),
        Some("eu-west-1")
    );
    let dict: &[&[u8]] = &[
        b"<ListAllMyBucketsResult>",
        b"<ListBucketResult>",
        b"<Buckets>",
        b"<Bucket><Name>",
        b"<Contents><Key>",
        b"<CommonPrefixes><Prefix>",
        b"<IsTruncated>true</IsTruncated>",
        b"<NextContinuationToken>",
        b"<ContinuationToken>",
        b"<Size>99999999999999999999</Size>",
        b"<Size>-1</Size>",
        b"<LastModified>9999-99-99T99:99:99Z</LastModified>",
        b"<!DOCTYPE x [<!ENTITY e \"ee\">]>",
        b"&amp;&#x0;",
        b"<Error><Code>",
        b"<Region>",
    ];
    smoke::run("amazons3_answers", &seeds, dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
