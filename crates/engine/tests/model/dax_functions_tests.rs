//! The functions of the DAX reference evaluated since 2026-12-23 (G442), run by `dax.evaluate`: the
//! financial functions, the distributions, the regressions, `EARLIER`, `ISONORAFTER`, `PATH`, the tests
//! of a value's type, tables as text.
//!
//! The expected values are the results of the examples of each function's page of Microsoft Learn's
//! public DAX reference (learn.microsoft.com/dax, `<name>-function-dax`, read 2026-12-23), to the
//! digits the pages give, or follow from their formulas; the calls the pages leave open are refused.
//! Documented, not oracle-checked.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use bicraft_engine::Session;

/// Employees and their bosses, cash flows, and a sale per row.
fn session() -> Session {
    let mut s = Session::new();
    let table = |name: &str, cols: &[(&str, &str)], source: &str| {
        let cols: Vec<Value> = cols
            .iter()
            .map(|(n, ty)| {
                json!({"type": "calculatedTableColumn", "name": n, "dataType": ty, "isNameInferred": true,
                       "isDataTypeInferred": true, "sourceColumn": format!("[{n}]")})
            })
            .collect();
        json!({"name": name, "columns": cols,
               "partitions": [{"name": name, "source": {"type": "calculated", "expression": source}}]})
    };
    let mut emp = table(
        "Emp",
        &[
            ("Id", "int64"),
            ("Boss", "int64"),
            ("Name", "string"),
            ("Pay", "double"),
        ],
        "DATATABLE(\"Id\", INTEGER, \"Boss\", INTEGER, \"Name\", STRING, \"Pay\", DOUBLE, \
         {{1, BLANK(), \"Ann\", 9.5}, {2, 1, \"Bob\", 7}, {3, 1, \"Cid\", 6.5}, {4, 3, \"Dee\", 4}, \
          {5, 3, \"Eve\", 6.5}})",
    );
    emp["measures"] = json!([
        {"name": "Heads", "expression": "COUNTROWS(Emp)"},
        {"name": "Paid", "expression": "SUM(Emp[Pay])",
         "detailRowsDefinition": {"expression": "SELECTCOLUMNS(Emp, \"Who\", Emp[Name])"}},
        {"name": "Drawn", "expression": "COUNTROWS(Emp)",
         "detailRowsDefinition": {"expression": "FILTER(ALL(Emp[Id]), RAND() < 0.5)"}}
    ]);
    let m = json!({"name": "m", "compatibilityLevel": 1601, "model": {"culture": "en-US", "tables": [
        emp,
        table("Loop", &[("Id", "string"), ("Up", "string")],
            "DATATABLE(\"Id\", STRING, \"Up\", STRING, {{\"a\", \"b\"}, {\"b\", \"a\"}, {\"c\", \"z\"}, \
             {\"d\", BLANK()}, {\"e\", \"d\"}, {\"e\", \"a\"}, {\"f\", \"d\"}, {\"f\", \"d\"}})"),
        table("Flow", &[("On", "dateTime"), ("Paid", "double")],
            "DATATABLE(\"On\", DATETIME, \"Paid\", DOUBLE, {{\"2014-01-01\", -10000}, {\"2014-03-01\", 2750}, \
             {\"2014-10-30\", 4250}, {\"2015-02-15\", 3250}, {\"2015-04-01\", 2750}})"),
        table("Info", &[("Country", "string"), ("State", "string"), ("Count", "int64")],
            "DATATABLE(\"Country\", STRING, \"State\", STRING, \"Count\", INTEGER, {{\"IND\", \"JK\", 20}, \
             {\"IND\", \"MH\", 25}, {\"IND\", \"WB\", 10}, {\"USA\", \"CA\", 5}, {\"USA\", \"WA\", 10}, \
             {\"USA\", BLANK(), BLANK()}})"),
    ], "roles": [{"name": "Reader", "modelPermission": "read"}]}});
    s.model = Some(bicraft_tmsl::read(&m.to_string()).unwrap());
    s
}

fn run(s: &mut Session, query: &str) -> Result<Value, String> {
    s.execute("dax.evaluate", &json!({ "query": query }))
}

/// The value of a scalar expression.
fn value(s: &mut Session, e: &str) -> Value {
    let v = run(s, &format!("EVALUATE ROW(\"v\", {e})")).unwrap_or_else(|x| panic!("{e}: {x}"));
    v["results"][0]["rows"][0]["[v]"].clone()
}

fn error(s: &mut Session, e: &str) -> String {
    match run(s, &format!("EVALUATE ROW(\"v\", {e})")) {
        Ok(v) => panic!("{e}: expected an error, got {v}"),
        Err(x) => x,
    }
}

/// `e` is `want` to the 15 digits of a page's example.
fn gives(s: &mut Session, e: &str, want: f64) {
    near(s, e, want, 1e-13);
}

fn near(s: &mut Session, e: &str, want: f64, within: f64) {
    let got = value(s, e);
    let x = got.as_f64().unwrap_or_else(|| panic!("{e}: {got}"));
    assert!(
        (x - want).abs() <= within * want.abs().max(1e-3),
        "{e}: {x}, not {want}"
    );
}

fn refused(s: &mut Session, e: &str) {
    let x = error(s, e);
    assert!(x.contains("not supported by bicraft's DAX evaluator"), "{e}: {x}");
}

/// An error of DAX, not something BIcraft does not evaluate.
fn fails(s: &mut Session, e: &str) {
    let x = error(s, e);
    assert!(!x.contains("not supported"), "{e}: {x}");
}

#[test]
fn annuities_give_the_references_examples() {
    let s = &mut session();
    gives(s, "PMT(0.08/12, 10, 10000, 0, 1)", -1030.16432717797);
    gives(s, "PMT(0.06/12, 18*12, 0, 50000)", -129.081160867991);
    gives(s, "PV(0.08/12, 12*20, 500.00, 0, 0)", -59777.1458511878);
    gives(s, "FV(0.06/12, 10, -200, -500, 1)", 2581.40337406012);
    gives(s, "NPER(0.12/12, -100, -1000, 10000, 1)", 59.6738656742946);
    gives(s, "RATE(4*12, -200, 8000)", 0.00770147248820137);
    gives(s, "IPMT(0.1/12, 1, 3*12, 8000)", -66.6666666666667);
    gives(s, "IPMT(0.1, 3, 3, 8000)", -292.447129909366);
    gives(s, "PPMT(0.1/12, 1, 2*12, 2000.00)", -75.6231860083663);
    gives(s, "PPMT(0.08, 10, 10, 200000.00)", -27598.0534624214);
    gives(
        s,
        "SUMX(GENERATESERIES(0, 3), ISPMT(0.1, [Value], 4, 4000))",
        -1000.0,
    );
    gives(s, "CUMIPMT(0.09/12, 30*12, 125000, 13, 24, 1)", -11052.3395838718);
    gives(s, "CUMIPMT(0.09/12, 30*12, 125000, 1, 1, 0)", -937.5);
    gives(
        s,
        "CUMPRINC(0.09/12, 30*12, 125000, 13, 24, 1)",
        -927.153472378062,
    );
    gives(s, "CUMPRINC(0.09/12, 30*12, 125000, 1, 1, 0)", -68.2782711809784);
    // the sums are those of the periods, payments at the beginning or at the end
    for due in [0, 1] {
        let each = format!("SUMX(GENERATESERIES(1, 30), IPMT(0.02, [Value], 48, 9000, 0, {due}))");
        let want = value(s, &each).as_f64().unwrap();
        near(s, &format!("CUMIPMT(0.02, 48, 9000, 1, 30, {due})"), want, 1e-12);
    }
    // without interest, and with blanks for 0
    gives(s, "PMT(0, 10, 1000)", -100.0);
    gives(s, "PV(BLANK(), 10, -5)", 50.0);
    gives(s, "NPER(0, -100, 1000)", 10.0);
    for e in [
        "PMT(0.1, 0.5, 100)",
        "PV(0.1, BLANK(), 100)",
        "IPMT(0.1, 4, 3, 100)",
        "ISPMT(0.1, 1, 0, 100)",
        "CUMIPMT(0, 10, 100, 1, 2, 0)",
        "CUMPRINC(0.1, 10, 100, 1, 2, 2)",
        "RATE(0, -200, 8000)",
        "RATE(10, 1, 1)",
    ] {
        fails(s, e);
    }
    refused(s, "PMT(0.1, 10, 100, 0, 2)");
    // (past the periods the page asks for, where the engine has a value too)
    gives(s, "ISPMT(0.1, 4, 4, 100)", 0.0);
}

#[test]
fn growth_and_depreciation_give_the_references_examples() {
    let s = &mut session();
    gives(s, "EFFECT(0.0525, 4)", 0.0535426673707584);
    gives(s, "NOMINAL(0.053543, 4)", 0.052500319868356);
    gives(s, "PDURATION(0.025, 2000, 2200)", 3.85986616262266);
    gives(s, "PDURATION(0.025/12, 1000, 1200)", 87.6054764193714);
    gives(s, "RRI(4*12, 10000, 21000)", 0.0155771057566627);
    gives(s, "SLN(30000, 7500, 10)", 2250.0);
    gives(s, "SYD(30000.00, 7500.00, 10, 1)", 4090.90909090909);
    gives(s, "SYD(30000.00, 7500.00, 10, 10)", 409.090909090909);
    gives(s, "DB(1000000, 0, 6, 1, 2)", 166666.666666667);
    // seven months in the first year, five in the one after the last
    gives(s, "DB(1000, 100, 4, 1, 7)", 1000.0 * 0.438 * 7.0 / 12.0);
    let left = 1000.0 - 1000.0 * 0.438 * 7.0 / 12.0;
    gives(
        s,
        "DB(1000, 100, 4, 5, 7)",
        left * 0.562f64.powi(3) * 0.438 * 5.0 / 12.0,
    );
    gives(s, "DDB(1000000, 0, 10, 5, 1.5)", 78300.9375);
    gives(
        s,
        "SUMX(GENERATESERIES(1, 10), DDB(2400, 300, 10, [Value]))",
        2100.0,
    );
    gives(s, "VDB(2400, 300, 10*365, 0, 1)", 1.31506849315068);
    gives(s, "VDB(2400, 300, 10*12, 6, 18, 3)", 540.185558199698);
    gives(s, "VDB(2400, 300, 10, 0, 0.875, 1.5)", 315.0);
    // the straight line takes over, unless it is told not to
    gives(s, "VDB(2400, 0, 10, 0, 10)", 2400.0);
    gives(
        s,
        "VDB(2400, 0, 10, 0, 10, 2, TRUE)",
        2400.0 * (1.0 - 0.8f64.powi(10)),
    );
    gives(
        s,
        "AMORLINC(2400, DATE(2008,8,19), DATE(2008,12,31), 300, 1, 0.15, 1)",
        360.0,
    );
    // the first, shorter period and the others make the cost less the salvage value
    gives(
        s,
        "SUMX(GENERATESERIES(0, 9), AMORLINC(2400, DATE(2008,8,19), DATE(2008,12,31), 300, [Value], 0.15, 1))",
        2100.0,
    );
    gives(s, "DOLLARDE(1.02, 16)", 1.125);
    gives(s, "DOLLARFR(1.125, 16)", 1.02);
    for e in [
        "EFFECT(0, 4)",
        "NOMINAL(0.05, 0)",
        "PDURATION(0.025, 0, 2200)",
        "RRI(0, 1, 2)",
        "SLN(1, 2, 0)",
        "SYD(1, 0, 3, 4)",
        "DB(1000, 100, 4, 5)",
        "DDB(1000, 100, 4, 5)",
        "VDB(2400, 300, 10, 2, 11)",
        "AMORLINC(2400, DATE(2008,8,19), DATE(2008,12,31), 300, 1, 0.15, 2)",
        "DOLLARDE(1.02, 0)",
    ] {
        fails(s, e);
    }
    // (from the middle of a period: what is left of it, then the next whole)
    let whole = |s: &mut Session, from: f64, to: f64| {
        let v = value(s, &format!("VDB(2400, 300, 10, {from}, {to})"));
        v.as_f64().unwrap()
    };
    let parts = whole(s, 0.5, 1.0) + whole(s, 1.0, 2.0);
    gives(s, "VDB(2400, 300, 10, 0.5, 2)", parts);
    refused(s, "DDB(100, 300, 10, 1)");
    // the last periods, which the page does not tell apart; an asset of four to five years
    let purchase = "2400, DATE(2008,8,19), DATE(2008,12,31), 300";
    refused(s, &format!("AMORDEGRC({purchase}, 6, 0.15, 1)"));
    fails(s, &format!("AMORDEGRC({purchase}, 1, 0.22, 1)"));
}

#[test]
fn securities_give_the_references_examples() {
    let s = &mut session();
    gives(s, "COUPDAYBS(DATE(2011,1,25), DATE(2011,11,15), 2, 1)", 71.0);
    gives(s, "COUPDAYS(DATE(2011,1,25), DATE(2011,11,15), 2, 1)", 181.0);
    gives(s, "COUPDAYSNC(DATE(2011,1,25), DATE(2011,11,15), 2, 1)", 110.0);
    // months of 30 days: a 31st is the 30th to the European count, to the US one after a 30th only
    // (then the two parts of the period do not add up to it)
    gives(s, "COUPDAYBS(DATE(2011,8,31), DATE(2011,11,15), 2, 4)", 105.0);
    refused(s, "COUPDAYBS(DATE(2011,8,31), DATE(2011,11,15), 2, 0)");
    gives(s, "COUPNUM(DATE(2007,1,25), DATE(2008,11,15), 2, 1)", 4.0);
    assert_eq!(
        value(s, "COUPNCD(DATE(2011,1,25), DATE(2011,11,15), 2, 1)"),
        json!("2011-05-15T00:00:00")
    );
    assert_eq!(
        value(s, "COUPPCD(DATE(2011,1,25), DATE(2011,11,15), 2, 1)"),
        json!("2010-11-15T00:00:00")
    );
    gives(
        s,
        "PRICE(DATE(2008,2,15), DATE(2017,11,15), 0.0575, 0.065, 100, 2, 0)",
        94.6343616213221,
    );
    // (the reference stops its search once the price is close: the tenth digit)
    near(
        s,
        "YIELD(DATE(2008,2,15), DATE(2016,11,15), 0.0575, 95.04287, 100, 2,0)",
        0.0650000068807314,
        1e-9,
    );
    gives(
        s,
        "DURATION(DATE(2018,7,1), DATE(2048,1,1), 0.08, 0.09, 2, 1)",
        10.9191452815919,
    );
    gives(
        s,
        "MDURATION(DATE(2008,1,1), DATE(2016,1,1), 0.08, 0.09, 2, 1)",
        5.73566981391884,
    );
    gives(
        s,
        "ODDFPRICE(DATE(2008,11,11), DATE(2021,3,1), DATE(2008,10,15), DATE(2009,3,1), 0.0785, 0.0625, 100.00, 2, 1)",
        113.597717474079,
    );
    near(
        s,
        "ODDFYIELD(DATE(2008,11,11), DATE(2021,3,1), DATE(2008,10,15), DATE(2009,3,1), 0.0575, 84.50, 100, 2, 0)",
        0.0772455415972989,
        1e-9,
    );
    gives(
        s,
        "ODDLPRICE(DATE(2008,2,7), DATE(2008,6,15), DATE(2007,10,15), 0.0375, 0.0405, 100, 2, 0)",
        99.8782860147213,
    );
    gives(
        s,
        "ODDLYIELD(DATE(2008,4,20), DATE(2008,6,15), DATE(2007,12,24), 0.0375, 99.875, 100, 2, 0)",
        0.0451922356291692,
    );
    gives(
        s,
        "ACCRINT(DATE(2007,3,1), DATE(2008,8,31), DATE(2008,5,1), 0.1, 1000, 2, 0)",
        116.944444444444,
    );
    gives(
        s,
        "ACCRINTM(DATE(2008,4,1), DATE(2008,6,15), 0.1, 1000, 3)",
        20.5479452054795,
    );
    gives(
        s,
        "DISC(DATE(2018,7,1), DATE(2048,1,1), 97.975, 100, 1)",
        0.000686384169121348,
    );
    gives(
        s,
        "INTRATE(DATE(2008,2,15), DATE(2008,5,15), 1000000, 1014420, 2)",
        0.05768,
    );
    gives(
        s,
        "RECEIVED(DATE(2008,2,15), DATE(2008,5,15), 1000000.00, 0.0575, 2)",
        1014584.6544071,
    );
    gives(
        s,
        "PRICEDISC(DATE(2008,2,16), DATE(2008,3,1), 0.0525, 100, 2)",
        99.7958333333333,
    );
    gives(
        s,
        "YIELDDISC(DATE(2008,2,16), DATE(2008,3,1), 99.795, 100, 2)",
        0.0528225719868583,
    );
    gives(
        s,
        "PRICEMAT(DATE(2008,2,15), DATE(2008,4,13), DATE(2007,11,11), 0.061, 0.061, 0)",
        99.9844988755569,
    );
    gives(
        s,
        "YIELDMAT(DATE(2008,3,15), DATE(2008,11,3), DATE(2007,11,8), 0.0625, 100.0123, 0)",
        0.0609543336915387,
    );
    gives(
        s,
        "TBILLEQ(DATE(2008,3,31), DATE(2008,6,1), 0.0914)",
        0.094151493565943,
    );
    gives(s, "TBILLPRICE(DATE(2008,3,31), DATE(2008,6,1), 0.09)", 98.45);
    gives(
        s,
        "TBILLYIELD(DATE(2008,3,31), DATE(2008,6,1), 98.45)",
        0.0914169629253426,
    );
    // a price and its yield are each other's, over one coupon or several
    for maturity in ["DATE(2008,4,20)", "DATE(2031,4,20)"] {
        let price = format!("PRICE(DATE(2008,2,15), {maturity}, 0.03, 0.041, 100, 4, 1)");
        near(
            s,
            &format!("YIELD(DATE(2008,2,15), {maturity}, 0.03, {price}, 100, 4, 1)"),
            0.041,
            1e-12,
        );
    }
    for e in [
        "PRICE(DATE(2017,2,15), DATE(2016,11,15), 0.0575, 0.065, 100, 2, 0)",
        "PRICE(DATE(2008,2,15), DATE(2017,11,15), 0.0575, 0.065, 100, 3, 0)",
        "COUPNUM(DATE(2007,1,25), DATE(2008,11,15), 2, 5)",
        "TBILLPRICE(DATE(2008,3,31), DATE(2009,6,1), 0.09)",
        "DISC(DATE(2018,7,1), DATE(2048,1,1), 0, 100, 1)",
    ] {
        fails(s, e);
    }
    // what the pages leave open
    for e in [
        "COUPPCD(DATE(2011,1,25), DATE(2011,6,30), 2, 1)",
        "COUPDAYBS(DATE(2011,1,31), DATE(2011,8,31), 2, 0)",
        "ACCRINT(DATE(2007,3,1), DATE(2008,8,31), DATE(2008,5,1), 0.1, 1000, 2, 0, FALSE)",
        "ODDFPRICE(DATE(2008,11,11), DATE(2021,3,1), DATE(2008,8,15), DATE(2009,3,1), 0.0785, 0.0625, 100, 2, 1)",
    ] {
        refused(s, e);
    }
}

#[test]
fn cash_flows_have_a_present_value_and_a_rate() {
    let s = &mut session();
    near(s, "XNPV(Flow, Flow[Paid], Flow[On], 0.09)", 2089.50, 1e-5);
    near(s, "XIRR(Flow, Flow[Paid], Flow[On])", 0.3749, 1e-3);
    // the rate makes the flows worth nothing, whatever it starts from
    near(
        s,
        "1 + XNPV(Flow, Flow[Paid], Flow[On], XIRR(Flow, Flow[Paid], Flow[On], 0.9))",
        1.0,
        1e-8,
    );
    gives(s, "XIRR(Flow, ABS(Flow[Paid]), Flow[On], 0.1, -1)", -1.0);
    fails(s, "XIRR(Flow, ABS(Flow[Paid]), Flow[On])");
    // the rate is the same whatever the order of the rows, and so is the present value, told from the first day
    near(
        s,
        "XIRR(Flow, -Flow[Paid], DATE(2030, 1, 1) - Flow[On])",
        1.0 / 1.374_858_597_687_371 - 1.0,
        1e-9,
    );
    // (the last date first)
    let back = "DATE(2020, 1, 1) - Flow[On]";
    let sorted = format!("XNPV(TOPN(100, Flow, {back}, ASC), Flow[Paid], {back}, 0.09)");
    let first = format!("MINX(Flow, {back})");
    let by_hand = format!("SUMX(Flow, Flow[Paid] / 1.09 ^ (({back} - {first}) / 365))");
    let want = value(s, &by_hand).as_f64().unwrap();
    near(s, &sorted, want, 1e-12);
    near(s, &format!("XNPV(Flow, Flow[Paid], {back}, 0.09)"), want, 1e-12);
}

#[test]
fn distributions_give_the_references_examples() {
    let s = &mut session();
    gives(s, "NORM.DIST(42, 40, 1.5, TRUE)", 0.908788780274132);
    near(s, "NORM.INV(0.908789, 40, 1.5)", 42.0000020095663, 1e-14);
    gives(s, "NORM.S.DIST(1.333333, TRUE)", 0.908788725604095);
    gives(s, "NORM.S.INV(0.908789)", 1.33333467304411);
    gives(s, "CHISQ.DIST(2, 2, TRUE)", 0.632120558828558);
    gives(s, "CHISQ.DIST.RT(2, 5)", 0.84914503608461);
    // (the page's 5.318520074 is the value for two degrees of freedom)
    near(s, "CHISQ.INV(0.93, 2)", 5.318520074, 1e-9);
    near(s, "CHISQ.INV(0.6, 2)", 1.832581464, 1e-9);
    gives(s, "T.DIST(60, 1, TRUE)", 0.994695326367377);
    gives(s, "T.DIST.2T(1.959999998, 60)", 0.054644929975921);
    gives(s, "T.DIST.RT(1.959999998, 60)", 0.0273224649879605);
    gives(s, "T.INV(0.75, 2)", 0.816496580927726);
    gives(s, "T.INV.2T(0.546449, 60)", 0.606533075825759);
    near(s, "CONFIDENCE.T(0.05, 1, 50)", 0.284196855, 1e-8);
    // values of the definitions: a half, a whole, a few terms
    gives(
        s,
        "NORM.S.DIST(0, FALSE)",
        (2.0 * std::f64::consts::PI).sqrt().recip(),
    );
    gives(s, "NORM.S.INV(0.5) + 1", 1.0);
    gives(s, "EXPON.DIST(0.2, 10, TRUE)", 1.0 - (-2.0f64).exp());
    gives(s, "EXPON.DIST(0.2, 10, FALSE)", 10.0 * (-2.0f64).exp());
    gives(s, "POISSON.DIST(2, 5, TRUE)", 18.5 * (-5.0f64).exp());
    gives(s, "POISSON.DIST(2, 5, FALSE)", 12.5 * (-5.0f64).exp());
    // (three draws of five at least: the beta distribution of 3 and 3)
    gives(s, "BETA.DIST(0.25, 3, 3, TRUE)", 0.103515625);
    gives(s, "BETA.DIST(2, 3, 3, TRUE, 1, 5)", 0.103515625);
    gives(s, "BETA.DIST(0.25, 3, 3, FALSE)", 30.0 * 0.0625 * 0.5625);
    gives(s, "BETA.INV(0.103515625, 3, 3, 1, 5)", 2.0);
    gives(
        s,
        "CONFIDENCE.NORM(0.05, 2.5, 50) * SQRT(50) / 2.5",
        1.95996398454005,
    );
    for e in [
        "NORM.DIST(1, 0, 0, TRUE)",
        "NORM.S.INV(1)",
        "CHISQ.DIST(-1, 2, TRUE)",
        "CHISQ.DIST(1, 0, TRUE)",
        "CONFIDENCE.T(0.05, 1, 1)",
        "EXPON.DIST(1, 0, TRUE)",
        "POISSON.DIST(-1, 2, TRUE)",
        "BETA.DIST(2, 3, 3, TRUE)",
    ] {
        fails(s, e);
    }
    refused(s, "T.DIST.2T(1, 2.5)");
    // (degrees of freedom are rounded by `T.DIST`; the parameters of a beta are not, and its inverse goes back)
    let three = value(s, "T.DIST(1, 3, TRUE)").as_f64().unwrap();
    gives(s, "T.DIST(1, 2.5, TRUE)", three);
    gives(s, "BETA.INV(BETA.DIST(0.3, 2.5, 0.75, TRUE), 2.5, 0.75)", 0.3);
}

/// The ends of a distribution and arguments no number holds: a value, an error or a refusal, never a
/// wrong value nor a call that does not end. (The values were worked out with 40 digits by another
/// program.)
#[test]
fn distributions_hold_at_their_ends() {
    let s = &mut session();
    // the density at a bound: a power of 0 is 0, or 1 when the power is 0
    gives(s, "BETA.DIST(0, 1, 3, FALSE)", 3.0);
    gives(s, "BETA.DIST(5, 4, 1, FALSE, 1, 5)", 1.0);
    fails(s, "BETA.DIST(0, 1, 1, FALSE)");
    fails(s, "BETA.DIST(0, 0.5, 1, FALSE)");
    for e in [
        "BETA.DIST(0, 2, 3, FALSE)",
        "BETA.DIST(1, 3, 2, FALSE)",
        "BETA.DIST(1, 20, 20, FALSE)",
        "BETA.DIST(0, 20, 20, TRUE)",
    ] {
        gives(s, e, 0.0);
    }
    // far in the tail, where the square of the value is past the largest double
    gives(s, "T.INV.2T(1E-200, 1) / 1E199", 6.366197723675813);
    gives(s, "T.INV(1E-300, 2) / 1E149", -7.071067811865475);
    gives(s, "T.DIST.RT(1E160, 1) * 1E160", std::f64::consts::FRAC_1_PI);
    gives(s, "T.DIST.RT(1E101, 1E300)", 0.0);
    // near the normal distribution, whatever the degrees of freedom (its tail lost its digits, and past
    // 10^16 the probability went above 1)
    gives(s, "T.DIST.RT(1.8, 1E6) * 100", 3.593_046_974_984_17);
    gives(s, "T.DIST.RT(3, 1E10) * 1000", 1.349_898_034_953_98);
    gives(s, "T.DIST.RT(3, 1E20) * 1000", 1.349_898_031_630_09);
    gives(s, "T.DIST(3, 1E300, TRUE)", 0.998_650_101_968_37);
    gives(s, "T.INV(0.75, 1E300)", 0.674_489_750_196_082);
    // more events than the series has terms for
    refused(s, "POISSON.DIST(1E16, 1E16, TRUE)");
    // (half, and two thirds of the density above it: so many events are told by another way than fewer)
    let beside = value(s, "POISSON.DIST(1E10, 1E10, TRUE)").as_f64().unwrap();
    near(s, "POISSON.DIST(1E10 + 1, 1E10 + 1, TRUE)", beside, 1e-12);
    gives(s, "POISSON.DIST(1E13, 9E12, TRUE)", 1.0);
    gives(s, "POISSON.DIST(9E12, 1E13, TRUE)", 0.0);
    refused(s, "BETA.DIST(0.5, 1E13, 1E13, TRUE)");
    // an infinite argument (1 / 0) made these run without end
    for e in [
        "BETA.DIST(0.5, 20, 20, FALSE, 0, 1 / 0)",
        "BETA.DIST(0.5, 20, 20, TRUE, 0, 1 / 0)",
    ] {
        fails(s, e);
    }
    refused(s, "POISSON.DIST(1 / 0, 5, FALSE)");
    refused(s, "POISSON.DIST(1 / 0, 5, TRUE)");
}

/// What is not a number is in no range (`COMBIN` counted to it without end), and a path has no item at
/// the smallest whole number (the position overflowed).
#[test]
fn counts_and_places_take_odd_numbers() {
    let s = &mut session();
    for e in ["COMBIN(0 / 0, 1E308)", "COMBINA(0 / 0, 1E15)", "COMBIN(5, 0 / 0)"] {
        fails(s, e);
    }
    gives(s, "COMBIN(1E9, 2)", 499_999_999_500_000_000.0);
    for f in ["PATHITEM", "PATHITEMREVERSE"] {
        assert_eq!(
            value(s, &format!("{f}(\"1|2\", -2 * 4611686018427387904)")),
            json!(null)
        );
        assert_eq!(
            value(s, &format!("{f}(\"1|2\", 1)")).as_str().map(str::len),
            Some(1)
        );
    }
}

/// A call that takes milliseconds, on every row of a table: the query stops at its time.
#[test]
fn a_long_function_on_every_row_stops_at_the_time_of_the_query() {
    let s = &mut session();
    let q = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 50000), POISSON.DIST(5E9, 5E9 + [Value], TRUE)))";
    let told = s.execute("dax.evaluate", &json!({"query": q, "timeout_ms": 100}));
    assert!(told.as_ref().is_err_and(|e| e.contains("budget")), "{told:?}");
}

#[test]
fn a_regression_gives_the_line_and_its_statistics() {
    let s = &mut session();
    let q = "EVALUATE LINESTX(DATATABLE(\"X\", DOUBLE, \"Y\", DOUBLE, {{1, 1}, {2, 3}, {3, 2}, {4, 5}}), [Y], [X])";
    let v = run(s, q).unwrap();
    let r = &v["results"][0]["rows"][0];
    // sums of squares by hand: 5 for x, 8.75 for y, 5.5 for both
    for (name, want) in [
        ("Slope1", 1.1),
        ("Intercept", 0.0),
        ("StandardErrorSlope1", (1.35f64 / 5.0).sqrt()),
        ("StandardErrorIntercept", (1.35f64 * 1.5).sqrt()),
        ("CoefficientOfDetermination", 6.05 / 8.75),
        ("StandardError", 1.35f64.sqrt()),
        ("FStatistic", 6.05 / 1.35),
        ("DegreesOfFreedom", 2.0),
        ("RegressionSumOfSquares", 6.05),
        ("ResidualSumOfSquares", 2.7),
    ] {
        let x = r[format!("[{name}]")].as_f64().unwrap_or(f64::NAN);
        assert!((x - want).abs() < 1e-12, "{name}: {x}, not {want}");
    }
    let names: Vec<&str> = v["results"][0]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names.first().copied(), Some("[Slope1]"));
    assert_eq!(names.len(), 10);
    // the columns of a table
    let v = run(
        s,
        "EVALUATE SELECTCOLUMNS(LINEST(Emp[Pay], Emp[Id]), \"n\", [DegreesOfFreedom])",
    )
    .unwrap();
    assert_eq!(v["results"][0]["rows"][0]["[n]"], 3);
    // (through the origin: one coefficient less, and no column for the intercept)
    let v = run(s, "EVALUATE LINEST(Emp[Pay], Emp[Id], FALSE)").unwrap();
    assert_eq!(v["results"][0]["columns"].as_array().unwrap().len(), 8);
    assert_eq!(v["results"][0]["rows"][0]["[DegreesOfFreedom]"], 4);
    for (q, why) in [
        ("LINESTX(Info, Info[Count], 1)", "without a value"),
        (
            "LINESTX(Emp, Emp[Pay], Emp[Id], 2 * Emp[Id])",
            "depends on the others",
        ),
    ] {
        let e = run(s, &format!("EVALUATE {q}")).unwrap_err();
        assert!(e.contains(why), "{q}: {e}");
    }
}

/// The rows of `Info` a condition keeps, as `Country/State`.
fn kept(s: &mut Session, condition: &str) -> String {
    let e = format!("CONCATENATEX(FILTER(Info, {condition}), Info[Country] & \"/\" & Info[State], \" \")");
    value(s, &e).as_str().unwrap_or_default().to_string()
}

#[test]
fn rows_after_a_place_of_a_sort_order() {
    let s = &mut session();
    let place = "(Info[Country], \"IND\", ASC, Info[State], \"MH\", ASC)";
    assert_eq!(kept(s, &format!("ISAFTER{place}")), "IND/WB USA/CA USA/WA USA/");
    assert_eq!(
        kept(s, &format!("ISONORAFTER{place}")),
        "IND/MH IND/WB USA/CA USA/WA USA/"
    );
    // a blank comes before the other values, and after them from the last one down
    assert_eq!(
        kept(s, "ISONORAFTER(Info[Count], BLANK(), ASC)"),
        kept(s, "TRUE()")
    );
    assert_eq!(
        kept(s, "ISAFTER(Info[Count], BLANK())"),
        "IND/JK IND/MH IND/WB USA/CA USA/WA"
    );
    assert_eq!(
        kept(s, "ISONORAFTER(Info[Count], 10, DESC)"),
        "IND/WB USA/CA USA/WA USA/"
    );
    // as a filter of CALCULATE, against a value of the context
    let q = "CONCATENATEX(VALUES(Info[Count]), VAR c = Info[Count] RETURN CALCULATE(SUM(Info[Count]), \
             ISONORAFTER(Info[Count], c, DESC)), \" \", Info[Count])";
    assert_eq!(value(s, q), json!(" 5 25 45 70"));
    refused(s, "ISONORAFTER(1, 2, 1)");
}

#[test]
fn a_column_is_read_in_an_outer_row() {
    let s = &mut session();
    // each employee's rank by pay, as the page's example builds one
    let rank = "CONCATENATEX(Emp, COUNTROWS(FILTER(Emp, EARLIER(Emp[Pay]) < Emp[Pay])) + 1, \" \", Emp[Id])";
    assert_eq!(value(s, rank), json!("1 2 3 5 3"));
    assert_eq!(value(s, &rank.replace("EARLIER", "EARLIEST")), json!("1 2 3 5 3"));
    // two passes out, a column an iterator added, a filter of CALCULATE
    let two = "SUMX(FILTER(Emp, Emp[Id] = 4), SUMX(FILTER(Emp, Emp[Id] = 2), \
               SUMX(FILTER(Emp, Emp[Id] = 1), 100 * EARLIER(Emp[Id], 2) + 10 * EARLIER(Emp[Id]) + Emp[Id])))";
    assert_eq!(value(s, two), json!(421));
    let added = "CONCATENATEX(ADDCOLUMNS(VALUES(Emp[Boss]), \"n\", CALCULATE(COUNTROWS(Emp))), \
                 COUNTROWS(FILTER(ADDCOLUMNS(VALUES(Emp[Boss]), \"n\", CALCULATE(COUNTROWS(Emp))), \
                 [n] >= EARLIER([n]))), \" \", Emp[Boss])";
    assert_eq!(value(s, added), json!("3 2 2"));
    let peers = "CONCATENATEX(Emp, CALCULATE(COUNTROWS(Emp), FILTER(ALL(Emp), Emp[Boss] = EARLIER(Emp[Boss]))), \
                 \" \", Emp[Id])";
    assert_eq!(value(s, peers), json!("1 2 2 2 2"));
    // a column of a table the query defines
    let own = run(
        s,
        "DEFINE TABLE T = SELECTCOLUMNS(Emp, \"Id\", Emp[Id], \"Pay\", Emp[Pay]) \
         EVALUATE ROW(\"v\", CONCATENATEX(T, COUNTROWS(FILTER(T, EARLIER(T[Pay]) < T[Pay])) + 1, \" \", T[Id]))",
    );
    assert_eq!(own.unwrap()["results"][0]["rows"][0]["[v]"], "1 2 3 5 3");
    fails(s, "SUMX(Emp, SUMX(Emp, EARLIER(Emp[Id], 0)))");
    refused(s, "SUMX(Emp, SUMX(Info, EARLIER(Emp[Id])))");
    refused(s, "SUMX(Emp, SUMX(Emp, SUMX(Emp, EARLIEST(Emp[Id]))))");
    // the error names the column, which the refusal of EARLIEST writes a call with
    for e in [
        "SUMX(Emp, EARLIER(Emp[Id]))",
        "SUMX(Emp, SUMX(Emp, SUMX(Emp, EARLIEST(Emp[Id]))))",
    ] {
        let x = error(s, e);
        assert!(x.contains("Emp") && x.contains("[Id]"), "{e}: {x}");
    }
}

#[test]
fn a_calculated_column_reads_earlier_rows_and_paths() {
    let s = &mut session();
    for (name, e) in [
        ("Rank", "COUNTROWS(FILTER(Emp, Emp[Pay] > EARLIER(Emp[Pay]))) + 1"),
        ("Path", "PATH(Emp[Id], Emp[Boss])"),
    ] {
        s.execute(
            "column.add",
            &json!({"table": "Emp", "name": name, "expression": e}),
        )
        .unwrap();
    }
    assert_eq!(
        value(s, "CONCATENATEX(Emp, Emp[Rank], \" \", Emp[Id])"),
        json!("1 2 3 5 3")
    );
    let paths = "CONCATENATEX(Emp, Emp[Path], \" \", Emp[Id])";
    assert_eq!(value(s, paths), json!("1 1|2 1|3 1|3|4 1|3|5"));
}

#[test]
fn a_path_goes_from_the_top_to_the_row() {
    let s = &mut session();
    let path = |id: &str| format!("SUMX(FILTER(Loop, Loop[Id] = \"{id}\"), LEN(PATH(Loop[Id], Loop[Up])))");
    gives(s, &path("d"), 1.0);
    // round in a circle, a parent of no row, one identifier with two parents
    for (id, why) in [
        ("a", "circle"),
        ("c", "not an identifier"),
        ("e", "several parents"),
    ] {
        let e = error(s, &path(id));
        assert!(e.contains(why), "{e}");
    }
    refused(s, &path("f"));
    fails(s, "CONCATENATEX(Emp, PATH(Emp[Id], Emp[Name]))");
    refused(
        s,
        "CALCULATE(CONCATENATEX(Emp, PATH(Emp[Id], Emp[Boss])), Emp[Id] = 4)",
    );
}

#[test]
fn the_type_of_a_value_is_told() {
    let s = &mut session();
    for (e, is) in [
        ("42", "ISINT64 ISINTEGER ISNUMERIC ISNUMBER"),
        ("4.2", "ISDOUBLE ISNUMERIC ISNUMBER"),
        ("3.1E-1", "ISDOUBLE ISNUMERIC ISNUMBER"),
        ("CURRENCY(4.2421)", "ISCURRENCY ISDECIMAL ISNUMERIC ISNUMBER"),
        ("DATE(2025, 7, 1)", "ISDATETIME ISNUMERIC ISNUMBER"),
        ("\"42\"", "ISSTRING ISTEXT"),
        ("\"\"", "ISSTRING ISTEXT"),
        ("TRUE", "ISBOOLEAN ISLOGICAL"),
        ("BLANK()", ""),
        ("[Heads]", "ISINT64 ISINTEGER ISNUMERIC ISNUMBER"),
        ("SUM(Emp[Pay])", "ISDOUBLE ISNUMERIC ISNUMBER"),
    ] {
        let told: Vec<&str> = [
            "ISINT64",
            "ISINTEGER",
            "ISDOUBLE",
            "ISCURRENCY",
            "ISDECIMAL",
            "ISDATETIME",
            "ISSTRING",
            "ISTEXT",
            "ISBOOLEAN",
            "ISLOGICAL",
            "ISNUMERIC",
            "ISNUMBER",
        ]
        .into_iter()
        .filter(|f| value(s, &format!("{f}({e})")) == json!(true))
        .collect();
        let mut want: Vec<&str> = is.split_whitespace().collect();
        want.sort_unstable();
        let mut told = told;
        told.sort_unstable();
        assert_eq!(told, want, "{e}");
    }
    // (numbers of two types are one, a decimal number: https://learn.microsoft.com/dax/if-function-dax)
    assert_eq!(value(s, "ISINT64(IF([Heads] > 1, 2, 2.5))"), json!(false));
    assert_eq!(value(s, "ISDOUBLE(IF([Heads] > 1, 2, 2.5))"), json!(true));
    // (a number beside a text varies, and a small one says nothing of its type)
    refused(s, "ISINT64(IF([Heads] > 1, 2, \"x\"))");
}

#[test]
fn a_table_is_written_as_text() {
    let s = &mut session();
    let people = "SELECTCOLUMNS(FILTER(Emp, Emp[Id] < 4), Emp[Id], \"Who \"\"now\"\"\", Emp[Name])";
    assert_eq!(
        value(s, &format!("TOCSV({people})")),
        json!("'Emp'[Id],[Who \"now\"]\n1,Ann\n2,Bob\n3,Cid")
    );
    assert_eq!(
        value(s, &format!("TOCSV({people}, 1, \";\", FALSE)")),
        json!("1;Ann")
    );
    let text = value(s, &format!("TOJSON({people}, 2)"));
    let told: Value = serde_json::from_str(text.as_str().unwrap()).expect("JSON");
    assert_eq!(
        told,
        json!({"header": ["'Emp'[Id]", "[Who \"now\"]"], "rowCount": 3, "data": [[1, "Ann"], [2, "Bob"]]})
    );
    // (decimal numbers and blanks too)
    assert_eq!(
        value(s, "TOCSV(Emp, 2)"),
        json!("'Emp'[Id],'Emp'[Boss],'Emp'[Name],'Emp'[Pay]\n1,,Ann,9.5\n2,1,Bob,7")
    );
    assert_eq!(value(s, "TOCSV({\"a,b\"})"), json!("[Value]\n\"a,b\""));
    refused(s, "TOCSV({CURRENCY(1)})");
    refused(s, "TOCSV({DATE(2024, 2, 29) + TIME(6, 0, 0)})");
    refused(s, "TOJSON({1.5})");
    assert_eq!(value(s, "TOCSV({\"a,b\"}, 10, \";\", FALSE)"), json!("a,b"));
}

#[test]
fn columns_are_counted_and_tables_named() {
    let s = &mut session();
    let one = |s: &mut Session, table: &str, column: &str| {
        let q = format!(
            "EVALUATE FILTER(COLUMNSTATISTICS(), [Table Name] = \"{table}\" && [Column Name] = \"{column}\")"
        );
        run(s, &q).unwrap()["results"][0]["rows"][0].clone()
    };
    let r = one(s, "Info", "Count");
    let told = ["[Min]", "[Max]", "[Cardinality]", "[Max Length]"].map(|c| r[c].as_f64());
    assert_eq!(told, [Some(5.0), Some(25.0), Some(5.0), None]);
    let r = one(s, "Info", "State");
    assert_eq!(
        (&r["[Min]"], &r["[Max]"], &r["[Max Length]"]),
        (&json!("CA"), &json!("WB"), &json!(2))
    );
    let e = run(s, "EVALUATE CALCULATETABLE(COLUMNSTATISTICS(), Emp[Id] = 1)").unwrap_err();
    assert!(e.contains("under a filter"), "{e}");
    assert_eq!(value(s, "COUNTROWS(TABLEOF(Emp[Id]))"), json!(5));
    assert_eq!(value(s, "SUMX(TABLEOF([Heads]), [Heads])"), json!(5));
    assert_eq!(value(s, "EVALUATEANDLOG([Heads], \"here\", 3)"), json!(5));
    assert_eq!(
        value(s, "COUNTROWS(EVALUATEANDLOG(FILTER(Emp, Emp[Id] > 2)))"),
        json!(3)
    );
}

#[test]
fn a_measures_detail_rows_are_its_expression_or_its_table() {
    let s = &mut session();
    let v = run(s, "EVALUATE DETAILROWS([Heads])").unwrap();
    assert_eq!(v["results"][0]["row_count"], 5);
    let v = run(s, "EVALUATE CALCULATETABLE(DETAILROWS([Paid]), Emp[Id] < 3)").unwrap();
    assert_eq!(
        v["results"][0]["rows"],
        json!([{"[Who]": "Ann"}, {"[Who]": "Bob"}])
    );
}

#[test]
fn random_numbers_are_drawn_for_each_row() {
    let s = &mut session();
    let many = "EVALUATE ADDCOLUMNS(GENERATESERIES(1, 200), \"r\", RAND(), \"n\", RANDBETWEEN(-1, 2))";
    let v = run(s, many).unwrap();
    let rows = v["results"][0]["rows"].as_array().unwrap().clone();
    let of = |name: &str| -> Vec<f64> { rows.iter().filter_map(|r| r[name].as_f64()).collect() };
    let (mut r, n) = (of("[r]"), of("[n]"));
    assert!(r.iter().all(|x| *x > 0.0 && *x < 1.0));
    r.sort_by(f64::total_cmp);
    r.dedup();
    assert_eq!(r.len(), 200);
    for want in [-1.0, 0.0, 1.0, 2.0] {
        assert!(n.contains(&want), "{want}");
    }
    assert!(n.iter().all(|x| (-1.0..=2.0).contains(x)));
    // drawn again by another query, once in a variable
    assert_ne!(value(s, "RAND()"), value(s, "RAND()"));
    assert_eq!(value(s, "VAR r = RAND() RETURN r - r").as_f64(), Some(0.0));
    fails(s, "RANDBETWEEN(2, 1)");
    // by row of a table of the model too, and a table made with one is not kept for the next query
    let apart = "COUNTROWS(DISTINCT(SELECTCOLUMNS(Emp, \"r\", RAND())))";
    assert_eq!(value(s, apart), 5);
    for some in ["FILTER(ALL(Emp[Id]), RAND() < 0.5)", "DETAILROWS([Drawn])"] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(Emp[Id], {some}, \"p\", SUM(Emp[Pay]))");
        let counts: BTreeSet<u64> = (0..60)
            .filter_map(|_| run(s, &q).unwrap()["results"][0]["row_count"].as_u64())
            .collect();
        assert!(counts.len() > 2, "{some}: {counts:?}");
    }
    // nor one whose filter reads the clock
    let paid = "EVALUATE SUMMARIZECOLUMNS(Flow[On], FILTER(ALL(Flow[On]), Flow[On] <= TODAY()), \
                \"p\", SUM(Flow[Paid]))";
    let mut rows_on = |day: &str| {
        let p = json!({"query": paid, "as_of": format!("{day}T12:00:00")});
        s.execute("dax.evaluate", &p).unwrap()["results"][0]["row_count"].clone()
    };
    assert_eq!(
        [rows_on("2014-02-01"), rows_on("2014-11-01")],
        [json!(1), json!(3)]
    );
}

/// What the model holds is listed to its author, and not to a reader held to a role, even when the
/// author asked first.
#[test]
fn roles_and_column_statistics_are_not_listed_under_a_role() {
    let s = &mut session();
    let by_id = |of: &str| {
        let f = format!("FILTER(ALL(Emp[Id]), COUNTROWS({of}) > 0)");
        format!("EVALUATE SUMMARIZECOLUMNS(Emp[Id], {f}, \"p\", SUM(Emp[Pay]))")
    };
    let queries = ["INFO.ROLES()", "COLUMNSTATISTICS()"].map(|of| (by_id(of), format!("EVALUATE {of}")));
    for (kept, plain) in &queries {
        assert_eq!(run(s, kept).unwrap()["results"][0]["row_count"], 5, "{kept}");
        run(s, plain).unwrap();
    }
    s.execute(
        "view.interact",
        &json!({"action": "view_as", "roles": ["Reader"]}),
    )
    .unwrap();
    for (kept, plain) in &queries {
        for q in [kept, plain] {
            let e = run(s, q).unwrap_err();
            assert!(e.contains("under the roles of the model"), "{q}: {e}");
        }
    }
}
