# Amazon S3 connector (`crates/amazons3`, `crates/sigv4`)

Status: implemented 2026-12-15 (G21). **It has not been tried against a real bucket or compared
with Power BI.** No AWS account was available. The REST API is implemented from the sources below,
and the connector is tested only against the scripted HTTP server of `crates/amazons3/src/fake.rs`,
which checks every request's signature on its own.

It runs `AmazonS3.Storage([url, roleArn, options])`, the function of Power Query's *Amazon S3*
connector (Preview), in BIcraft's Power Query evaluator. It works over S3's REST API, signs each
request with an access key (AWS Signature Version 4), and reads over HTTPS unless the caller turns
encryption off. It is opt-in like the other connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["amazons3"]` (CLI `--allow-connector amazons3`).

**Sources.**

- Microsoft Learn, *Amazon S3* (Power Query connector page, Preview): data source kind
  `AmazonS3`; the function has no required parameter; a blank `url` browses the buckets the
  access key owns, and the sample URL is `https://<bucket>.s3.<region>.amazonaws.com`; `roleArn`
  is only for SPN authentication; `options` is a record with no documented field; authentication
  is an access key or Microsoft Entra ID. Learn documents no Navigator.
- AWS documentation:
  - *Signature Version 4 for API requests*, and S3's *Authenticating requests: Using the
    Authorization header* with its worked examples (a GET with a Range, a list, a subresource, a
    PUT), which `bicraft-sigv4`'s tests check signature by signature;
  - the S3 API reference for *ListBuckets*, *ListObjectsV2*, *GetObject* and *Error responses*;
  - *Virtual hosting of buckets*, and *Bucket naming rules*.
- BIcraft's own black-box record of Desktop 2.159.1231.0's M library
  (`crates/mlang/tests/oracle/m_signatures.json`) does not list `AmazonS3.Storage`.

## The function

| Call | Returns |
|---|---|
| `AmazonS3.Storage()`, or a regional endpoint with no bucket (`https://s3.us-east-2.amazonaws.com`) | The access key's buckets: `Name` (text), `Data` (the bucket's top folder, listed when used, in the bucket's own region) |
| `AmazonS3.Storage(url)`, `url` a bucket or a folder in it | One folder level: the folders first, then the files |

A folder's columns are `Content`, `Name`, `Extension`, `Date accessed`, `Date modified`,
`Date created`, `Attributes` and `Folder Path`:

- `Content` is a folder's next-level table, or a file's bytes, read with one GET when it is used;
- `Name` is the part of the key after the folder's prefix;
- `Extension` is lower case with its dot;
- `Date modified` is the object's `LastModified`; the other two dates are null, since S3 keeps
  neither;
- `Attributes` holds `Content Type` (null), `Kind` (`Folder` or `File`), `Size`, `Directory` and
  `Storage Class`;
- `Folder Path` is the folder's URL, with a trailing `/`.

An object whose key is the folder's own prefix (a folder marker) is left out. This shape is
BIcraft's own, the one of `AzureStorage.DataLake` with `HierarchicalNavigation = true`. Learn
documents none, and it has not been compared with Power BI.

**URLs.**

- Virtual-hosted URLs `https://<bucket>.s3.<region>.amazonaws.com[/folder/]` and path-style URLs
  `https://s3.<region>.amazonaws.com/<bucket>[/folder/]` are accepted, and so are the legacy
  forms `s3.amazonaws.com` (us-east-1), `s3-<region>` and `s3.dualstack.<region>`.
- The region is read from the host.
- A bucket name is 3 to 63 characters of `a-z`, `0-9`, `.` and `-`.
- A bucket whose name has a dot is reached path style over HTTPS, because the wildcard
  certificate does not cover it.
- `localhost`, an IP address, or `BICRAFT_AMAZON_S3_ENDPOINT` mean path style in us-east-1. These
  are for tests; other S3-compatible hosts are not supported.
- `s3://` URLs, query strings, fragments and user info are refused. `http://` is refused unless
  `BICRAFT_AMAZON_S3_ENCRYPT=0`.

**Arguments.** A non-empty `roleArn` is refused, with the reason that Learn ties it to Microsoft
Entra ID authentication, which BIcraft does not run for AWS. An `options` record is refused if it
has any non-null field.

## Requests

Every request is a signed `GET`. Its signed headers are `host`, `x-amz-content-sha256` (the hash
of the empty payload), `x-amz-date`, and `x-amz-security-token` when the key carries a session
token. The `Authorization` header is `AWS4-HMAC-SHA256 Credential=<id>/<date>/<region>/s3/aws4_request,
SignedHeaders=…, Signature=…`.

The canonical request is built as follows:

- the path is URI-encoded, slashes kept, and never normalized;
- the query pairs are encoded, slashes included, then sorted;
- an empty value keeps its `=`;
- header names are lower case, their values trimmed with inner spaces collapsed.

| Table | Request | Answer read |
|---|---|---|
| buckets | `GET /?max-buckets=1000[&continuation-token=…]` | `ListAllMyBucketsResult`: `Buckets/Bucket` (`Name`, `CreationDate`, `BucketRegion`), `ContinuationToken` |
| folder | `GET /?list-type=2&delimiter=/&prefix=<folder>[&continuation-token=…]` | `ListBucketResult`: `Contents` (`Key`, `LastModified`, `Size`, `StorageClass`), `CommonPrefixes/Prefix`, `IsTruncated`, `NextContinuationToken` |
| file | `GET /<key>` | the bytes |

A listed bucket is reached virtual-hosted on AWS when its name has no dot, else path style on its
region's endpoint (`s3.<BucketRegion>.amazonaws.com`).

## Errors and bounds

- S3's `Error` body (`Code`, `Message`, `Region`, `Endpoint`) is read, and its code and message
  are quoted.
- `PermanentRedirect`, `AuthorizationHeaderMalformed`, a 301 or a 307 name the bucket's other
  region.
- A 401 or 403 is a credential error that names `source.credentials {kind: amazons3}`.
- A 400, 404, 409, 412 or 416 is a catchable `DataSource.Error`. Other statuses are network
  errors.
- A request has one deadline from the connection to the last byte: 10 minutes, with 15 s to
  connect.
- A listing page is at most 16 MiB of XML, parsed without a DTD and with at most 1 048 576 nodes.
- A listing is at most 10 000 pages and the evaluator's row cap. A continuation token sent back
  twice is an error, and so is a truncated page with no token.
- A file is at most the evaluator's byte cap.
- There is no proxy and no redirect.
- The secret access key and the session token are never logged, returned or shown in an error:
  every error passes through `AccessKey::scrub`, and `AccessKey`'s `Debug` hides them. A key id
  is 16 to 128 letters or digits, a secret 1 to 256 visible ASCII characters, and a token at
  most 16 KiB.

## Engine

- `source.credentials {kind: amazons3, url?, access_key_id, secret_access_key, session_token?}`
  keeps the key in memory for the session; `clear: true` forgets it.
  Without a `kind`, a call that names `access_key_id`, `secret_access_key` or `session_token`
  is taken as kind `amazons3`.
  - A key is kept by source: the bucket's URL (its origin, plus `/<bucket>` in path style), or
    `AmazonS3` for the buckets of a call without a URL.
  - Without a key, the connector reads `BICRAFT_AMAZON_S3_ACCESS_KEY_ID`,
    `BICRAFT_AMAZON_S3_SECRET_ACCESS_KEY` and `BICRAFT_AMAZON_S3_SESSION_TOKEN`.
- Privacy levels (`source.privacy {kind: amazons3, source: url}`) and Data source settings key a
  bucket by its URL; a bucket's level covers its folders.
- `source.navigate {kind: amazons3}` lists the buckets. Each item's `m` is
  `AmazonS3.Storage(){[Name="…"]}[Data]` followed by the column selection.
- `source.navigate {kind: amazons3, url}` gives the bucket or folder as one item,
  `AmazonS3.Storage(url)`.
- Preview and load with `allow_connectors: ["amazons3"]`.
- Data source settings list the sources with their credential, `key`.
- The app has no Get data entry yet.

## Not done

- A real bucket, and a comparison with Power BI (the columns and the Navigator's M).
- The Get data gallery entry, and editing the key in Data source settings' window.
- `roleArn` and Microsoft Entra ID sign-in.
- S3-compatible hosts other than AWS, and `s3://` URLs.
- Keys with control characters that XML cannot carry (`encoding-type=url` is not asked).
