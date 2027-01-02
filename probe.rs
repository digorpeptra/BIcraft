

#[test]
fn probe_kept_blank_member() {
    const BIG: i64 = 1_152_921_504_606_846_998;
    let tail = "AVERAGEX(CALCULATETABLE(FILTER(Sales, Sales[Qty] > 0), ALL(Cal)), ";
    let bodies = [
        format!("{tail}1 * COUNTROWS(VALUES(Prod[Name])))"),
        format!("{tail}COUNTROWS(VALUES(Prod[Name])))"),
        "AVERAGEX(CALCULATETABLE(Sales, ALL(Cal)), COUNTROWS(VALUES(Prod[Name])))".to_string(),
        "AVERAGEX(FILTER(Sales, Sales[Qty] > 0), COUNTROWS(VALUES(Prod[Name])))".to_string(),
        "CALCULATE(AVERAGEX(FILTER(Sales, Sales[Qty] > 0), COUNTROWS(VALUES(Prod[Name]))), ALL(Cal))".to_string(),
    ];
    for (label, keys, both, marked, rest) in [
        ("as drawn", [BIG, BIG - 9, BIG + 1979], true, true, true),
        ("small keys", [1, 2, 3], true, true, true),
        ("one sold", [1, 1, 3], true, true, true),
        ("the other sold", [1, 3, 1], true, true, true),
        ("one way", [1, 2, 3], false, true, true),
        ("not marked", [1, 2, 3], true, false, true),
        ("few columns", [1, 2, 3], true, true, false),
        ("all sold", [1, 1, 1], true, true, true),
    ] {
        let mut d = Few::new();
        d.0.both = both;
        d.0.calendar = if marked { Told::Marked } else { Told::Related };
        d.0.seg = 65_536;
        d.row("Prod", &[("Id", CellValue::Int(keys[0])), ("Cat", text("K0")), ("Name", text("x")), ("Price", CellValue::Decimal(160_000)), ("Size", CellValue::Real(14.0))]);
        for (k, (day, ship, qty)) in [(44_287.0, 44_217.0, -9_007_199_254_740_993), (54_288.0, 44_233.0, 6)].into_iter().enumerate() {
            let mut cells = vec![("Date", CellValue::DateTime(day)), ("Ship", CellValue::DateTime(ship)), ("Prod", CellValue::Int(keys[k + 1])), ("Qty", CellValue::Int(qty))];
            if rest {
                cells.extend([("Amount", CellValue::Decimal(240_000)), ("Weight", CellValue::Real(6.0)), ("Tag", text("Zz"))]);
            }
            d.row("Sales", &cells);
        }
        for body in &bodies {
            let q = format!("EVALUATE ADDCOLUMNS(VALUES(Sales[Ship]), \"v0\", {body}) ORDER BY Sales[Ship]");
            for first in [None, Some(false)] {
                let mut s = session(&d.0);
                let mut out = Vec::new();
                if first.is_some() {
                    out.push(("reference", evaluate(&mut s, &q, false)));
                }
                out.push(("warm", answer(&mut s, &q, Way::Warm)));
                out.push(("again", answer(&mut s, &q, Way::Warm)));
                out.push(("cold", answer(&mut s, &q, Way::Cold)));
                out.push(("warm", answer(&mut s, &q, Way::Warm)));
                out.push(("nofacts", answer(&mut s, &q, Way::NoFacts)));
                out.push(("noiterx", answer(&mut s, &q, Way::NoIterx)));
                out.push(("large", answer(&mut s, &q, Way::Large)));
                let line: Vec<String> = out.iter().map(|(w, a)| match a {
                    Ok(a) => format!("{w}={:?}", rows_of(a).iter().map(|r| r["[v0]"].to_string()).collect::<Vec<_>>()),
                    Err(e) => format!("{w}=ERR {e}"),
                }).collect();
                println!("PROBE {label} | {body} | {}", line.join(" "));
            }
        }
    }
}
