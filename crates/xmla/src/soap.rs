//! The SOAP requests of XML for Analysis ([MS-SSAS] 3.1.4.2 `Discover`, 3.1.4.3 `Execute`): one
//! envelope per request, in clear text XML (no binary XML, no compression: the client's
//! negotiation flags ask for neither, [`crate::client`]), no session. `Execute` carries the
//! statement in `Command/Statement` ([MS-SSAS] 3.1.4.3.2.1.1.2) and asks, in its `PropertyList`
//! ([MS-SSAS] 3.1.4.2.2.1.2.1), for `Format` `Tabular` and `Content` `SchemaData` (or `Schema` for
//! the columns alone), so an MDX statement's answer is a flat rowset as a DAX one is; `Timeout` is
//! in seconds and `Catalog` names the database. The MDX query of a cube's view asks instead for
//! `Format` `Multidimensional`, `AxisFormat` `TupleFormat` and `Content` `Data` ([`mdx`]); a
//! `Discover` of a schema rowset may carry restrictions (`CATALOG_NAME`, `CUBE_NAME`). AtScale's
//! schema rowsets are read as its Data Catalog API documents them, a `SELECT … FROM
//! $system.<rowset>` statement in a tabular `Execute` ([`select`]).
//!
//! Role: write request

/// The XML for Analysis namespace, also the SOAP action's prefix.
pub const NS_XMLA: &str = "urn:schemas-microsoft-com:xml-analysis";

/// `text` with the five XML special characters escaped; characters XML 1.0 cannot carry
/// (control characters other than tab, line feed and carriage return) refused.
pub fn escape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(c),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {
                return Err(format!(
                    "the text holds the character U+{:04X}, which XML cannot carry",
                    u32::from(c)
                ));
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

fn envelope(body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body>{body}</soap:Body></soap:Envelope>"
    )
}

/// The `PropertyList` of a request: `(name, value)` pairs, the values escaped.
fn properties(list: &[(&str, &str)]) -> Result<String, String> {
    let mut out = String::from("<Properties><PropertyList>");
    for (name, value) in list {
        out.push_str(&format!("<{name}>{}</{name}>", escape(value)?));
    }
    out.push_str("</PropertyList></Properties>");
    Ok(out)
}

/// A `Discover` of the schema rowset `request_type` (`DBSCHEMA_CATALOGS`, `MDSCHEMA_CUBES`, …)
/// with the `restrictions` (`(column, value)` pairs, none for the whole rowset).
pub fn discover(
    request_type: &str,
    restrictions: &[(&str, &str)],
    props: &[(&str, &str)],
) -> Result<String, String> {
    let mut list = String::new();
    for (name, value) in restrictions {
        list.push_str(&format!("<{name}>{}</{name}>", escape(value)?));
    }
    Ok(envelope(&format!(
        "<Discover xmlns=\"{NS_XMLA}\"><RequestType>{}</RequestType><Restrictions><RestrictionList>{list}</RestrictionList></Restrictions>{}</Discover>",
        escape(request_type)?,
        properties(props)?
    )))
}

/// An `Execute` of the MDX query `statement` in the database `catalog`, its answer a
/// multidimensional data set of tuples, without its schema.
pub fn mdx(statement: &str, catalog: &str, props: &[(&str, &str)]) -> Result<String, String> {
    let mut list = vec![
        ("Catalog", catalog),
        ("Format", "Multidimensional"),
        ("AxisFormat", "TupleFormat"),
        ("Content", "Data"),
    ];
    list.extend_from_slice(props);
    Ok(envelope(&format!(
        "<Execute xmlns=\"{NS_XMLA}\"><Command><Statement>{}</Statement></Command>{}</Execute>",
        escape(statement)?,
        properties(&list)?
    )))
}

/// An `Execute` of `statement` (DAX or MDX) in the database `catalog`; `schema_only` asks for
/// the rowset's columns without its rows.
pub fn execute(
    statement: &str,
    catalog: &str,
    schema_only: bool,
    props: &[(&str, &str)],
) -> Result<String, String> {
    tabular(statement, Some(catalog), schema_only, props)
}

/// An `Execute` of a `SELECT … FROM $system.<rowset>` statement (AtScale's Data Catalog API), in
/// the catalog `catalog` when given (none for the catalogs themselves), its answer a rowset.
pub fn select(statement: &str, catalog: Option<&str>, props: &[(&str, &str)]) -> Result<String, String> {
    tabular(statement, catalog, false, props)
}

fn tabular(
    statement: &str,
    catalog: Option<&str>,
    schema_only: bool,
    props: &[(&str, &str)],
) -> Result<String, String> {
    let mut list: Vec<(&str, &str)> = catalog.map(|c| ("Catalog", c)).into_iter().collect();
    list.extend([
        ("Format", "Tabular"),
        ("Content", if schema_only { "Schema" } else { "SchemaData" }),
    ]);
    list.extend_from_slice(props);
    Ok(envelope(&format!(
        "<Execute xmlns=\"{NS_XMLA}\"><Command><Statement>{}</Statement></Command>{}</Execute>",
        escape(statement)?,
        properties(&list)?
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_escape_their_texts() {
        let x = execute(
            "EVALUATE FILTER('T', [a] < \"&\")",
            "Shop & Co",
            false,
            &[("Timeout", "60")],
        )
        .unwrap();
        assert!(
            x.contains("<Statement>EVALUATE FILTER(&apos;T&apos;, [a] &lt; &quot;&amp;&quot;)</Statement>"),
            "{x}"
        );
        assert!(x.contains("<Catalog>Shop &amp; Co</Catalog><Format>Tabular</Format><Content>SchemaData</Content><Timeout>60</Timeout>"), "{x}");
        assert!(roxmltree::Document::parse(&x).is_ok());
        let d = discover("DBSCHEMA_CATALOGS", &[], &[]).unwrap();
        assert!(
            d.contains("<RequestType>DBSCHEMA_CATALOGS</RequestType>")
                && roxmltree::Document::parse(&d).is_ok()
        );
        let d = discover("MDSCHEMA_CUBES", &[("CATALOG_NAME", "A&B")], &[]).unwrap();
        assert!(
            d.contains("<RestrictionList><CATALOG_NAME>A&amp;B</CATALOG_NAME></RestrictionList>"),
            "{d}"
        );
        assert!(escape("a\u{0}b").is_err());
        assert_eq!(escape("a\r\nb").unwrap(), "a&#13;\nb");
    }
}
