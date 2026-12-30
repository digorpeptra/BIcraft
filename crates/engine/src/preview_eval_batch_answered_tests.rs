//! Questions that no report asks: functions given what they do not take, orders and periods that are computed, conditions that
//! read the filters of their row, names that are nothing. The plan by blocks answers each as the general evaluator does, its
//! errors in the same words, and leaves none (G933): there is nobody behind it.

use super::super::same_tests::{Data, EXACT, agree, plain, reference, session, several, view_as_reader};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::coverage_tests::model as coverage;
use super::tests::{as_the_reference, by_blocks};

#[test]
fn odd_questions_are_answered_as_the_general_evaluator_does() {
    type Model = fn(&mut Rng) -> Data;
    let models: [(u64, Model); 3] = [(7, plain), (5, coverage), (11, |r| several(r, true))];
    let mut wrong = Vec::new();
    for (seed, model) in models {
        let d = model(&mut Rng(seed));
        let mut s = session(&d);
        view_as_reader(&mut s, &d);
        for q in ODD {
            let (got, why) = by_blocks(&mut s, q);
            let want = reference(&mut s, q);
            if why.is_some() || !as_the_reference(&want, &got, false) {
                wrong.push(format!("{seed} {q}\n  {why:?}\n  want {want:?}\n  got  {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A table of the query that has the name of one of the model, which a variable before it reads: said to rename it, whichever
/// evaluates. So the plan has no table under two names to tell apart.
#[test]
fn a_table_that_hides_one_read_before_it_is_refused_with_the_query() {
    let mut s = session(&plain(&mut Rng(7)));
    for of in ["COUNTROWS(Sales)", "FILTER(Sales, Sales[Qty] > 2)", "[Units]"] {
        let q = format!(
            "DEFINE VAR one = {of} TABLE Sales = SELECTCOLUMNS({{1, 2}}, \"Qty\", [Value]) EVALUATE ROW(\"a\", COUNTROWS(Sales))"
        );
        let (got, _) = by_blocks(&mut s, &q);
        let (got, want) = (got.unwrap_err(), reference(&mut s, &q).unwrap_err());
        assert_eq!(got, want, "{q}");
        assert!(got.contains("give the query's table another name"), "{q}: {got}");
    }
}

/// A window that names no relation goes over `ALLSELECTED` of its columns (<https://learn.microsoft.com/dax/window-function-dax>):
/// inside an iterator the iterator's rows, whether `ALLSELECTED` is written elsewhere in the question or not, in every way of
/// evaluating.
#[test]
fn a_window_without_a_relation_goes_over_the_iterators_rows() {
    let mut s = session(&plain(&mut Rng(7)));
    let rows = "FILTER(VALUES(T[n]), T[n] < 3)";
    let over = |x: &str| {
        format!(
            "DEFINE TABLE T = DATATABLE(\"n\", INTEGER, {{{{1}}, {{2}}, {{3}}, {{4}}}}) EVALUATE ROW(\"v\", \
             SUMX({rows}, COUNTROWS(WINDOW(1, ABS, -1, ABS, ORDERBY(T[n])))){x})"
        )
    };
    for q in [over(""), over(", \"w\", COUNTROWS(ALLSELECTED(T[n]))")] {
        let (plan, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None);
        for a in [plan, evaluate(&mut s, &q, true), reference(&mut s, &q)] {
            let got = a.unwrap()["results"][0]["rows"][0]["[v]"].as_i64();
            // (each of the two rows sees both)
            assert_eq!(got, Some(4), "{q}");
        }
    }
}

/// A zero is told without a minus, a group's key too, whichever of its rows comes first.
#[test]
fn a_zero_is_told_without_a_sign() {
    let mut s = session(&plain(&mut Rng(7)));
    for q in [
        "EVALUATE ROW(\"z\", 0 * -1.5)",
        "EVALUATE GROUPBY(ADDCOLUMNS(DATATABLE(\"n\", INTEGER, {{1}, {2}, {3}}), \"k\", 0.0 * ([n] - 2.5)), [k], \"c\", \
         COUNTX(CURRENTGROUP(), 1))",
    ] {
        for a in [
            by_blocks(&mut s, q).0,
            evaluate(&mut s, q, true),
            reference(&mut s, q),
        ] {
            let got = a.unwrap()["results"][0]["rows"].to_string();
            assert!(!got.contains('-'), "{q}: {got}");
        }
    }
}

/// A chain of more operands than are nested one in another, whose types the calculation items that apply decide.
#[test]
fn a_long_chain_takes_its_types_from_the_items_that_apply() {
    let d = coverage(&mut Rng(5));
    let mut s = session(&d);
    view_as_reader(&mut s, &d);
    let long = |of: &str| vec![of; 70].join(" + ");
    for x in [
        long("[Units]"),
        format!("{} - 0.5", long("[Amt]")),
        format!("1 + {}", long("[Rate]")),
    ] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(Calc[Name], Prod[Cat], \"a\", {x})");
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None);
        assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}: {got:?}");
    }
}

const ODD: &[&str] = &[
    // (a column of the query that holds texts is made of its different values)
    "DEFINE COLUMN Sales[k] = LEFT(Sales[Tag], 1) EVALUATE SUMMARIZECOLUMNS(Sales[k], \"u\", [Units])",
    "DEFINE COLUMN Sales[k] = IF(Sales[Qty] > 1, UPPER(Sales[Tag]), Sales[Tag]) COLUMN Sales[l] = Sales[k] & \"\" \
     EVALUATE ADDCOLUMNS(VALUES(Sales[l]), \"n\", CALCULATE(COUNTROWS(Sales)), \"m\", UNICODE(Sales[l]))",
    "EVALUATE ROW(\"a\", RANKX(ALL(Prod[Cat]), [Units], , MAX(Sales[Qty])))",
    "EVALUATE ADDCOLUMNS(VALUES(Prod[Cat]), \"a\", RANKX(ALL(Prod[Cat]), [Units], , IF([Lines]>3,1,0)))",
    "EVALUATE ROW(\"a\", 1 = 1 = TRUE())",
    "EVALUATE ROW(\"a\", COUNTROWS(FILTER(Sales, Sales[Qty] > 1 = Sales[Paid])))",
    "EVALUATE ROW(\"a\", 3 > 2 > 1)",
    "EVALUATE ROW(\"a\", COUNTROWS(DATESMTD(Sales[Date])))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], DATEADD(Sales[Date], -1, MONTH)))",
    "EVALUATE ROW(\"a\", COUNTROWS(VALUES(FILTER(Prod, Prod[Price] > 0))))",
    "EVALUATE ROW(\"a\", VAR t = Prod RETURN COUNTROWS(VALUES(t)))",
    "EVALUATE ROW(\"a\", COUNTROWS(VALUES(DISTINCT(Prod))))",
    "EVALUATE ROW(\"a\", COUNTROWS(DISTINCT(FILTER(Prod, Prod[Price] > 0))))",
    "EVALUATE ROW(\"a\", COUNTROWS(RELATEDTABLE(FILTER(Sales, Sales[Qty]>0))))",
    "EVALUATE ADDCOLUMNS(VALUES(Prod[Cat]), \"a\", COUNTROWS(RELATEDTABLE(FILTER(Sales, Sales[Qty]>0))))",
    "EVALUATE ADDCOLUMNS(Prod, \"a\", VAR s = Sales RETURN COUNTROWS(RELATEDTABLE(s)))",
    "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], Prod[Cat], \"a\", [Units])",
    "EVALUATE SUMMARIZECOLUMNS(\"a\", [Units])",
    "EVALUATE SUMMARIZE(Sales, \"a\", [Units])",
    "EVALUATE SUMMARIZE(Sales)",
    "EVALUATE ROW(\"a\", SELECTEDMEASURE())",
    "EVALUATE ROW(\"a\", ISSELECTEDMEASURE([Units]))",
    "EVALUATE ROW(\"a\", SELECTEDMEASURENAME())",
    "EVALUATE ROW(\"a\", IF(FALSE(), AMORDEGRC(1,2,3,4,5,6), 7))",
    "EVALUATE ROW(\"a\", AMORDEGRC(1,2,3,4,5,6))",
    "EVALUATE ROW(\"a\", USEROBJECTID())",
    "EVALUATE ROW(\"a\", APPROXIMATEDISTINCTCOUNT(Sales[Tag]))",
    "EVALUATE SAMPLECARTESIANPOINTSBYCOVER(0, Prod, Prod[Price], Prod[Size])",
    "EVALUATE SAMPLECARTESIANPOINTSBYCOVER(5, Prod, Prod[Price], Prod[Size])",
    "EVALUATE SAMPLEAXISWITHLOCALMINMAX(5, Prod, Prod[Price], Prod[Size])",
    "EVALUATE ROW(\"a\", TEXTSIMILARITY(\"a\", \"b\"))",
    "EVALUATE ROW(\"a\", PERCENTILE.INC([Units], 0.5))",
    "EVALUATE ROW(\"a\", SUMX(ADDCOLUMNS(Prod, \"@x\", 1), PERCENTILE.INC([@x], 0.5)))",
    "EVALUATE ROW(\"a\", MEDIAN([Units]))",
    "EVALUATE ROW(\"a\", Prod)",
    "EVALUATE ROW(\"a\", VALUES(Prod))",
    "EVALUATE ROW(\"a\", {(1,2)})",
    "EVALUATE ROW(\"a\", {1})",
    "EVALUATE ROW(\"a\", COUNTROWS(Prod[Cat]))",
    "EVALUATE ROW(\"a\", COUNTROWS([Units]))",
    "EVALUATE ROW(\"a\", FIRSTNONBLANK(Prod, 1))",
    "EVALUATE ROW(\"a\", FIRSTNONBLANK(SUMMARIZE(Sales, Sales[Tag], Sales[Paid]), 1))",
    "EVALUATE FIRSTNONBLANK(Prod[Name], [Units])",
    "EVALUATE ROW(\"a\", FIRSTNONBLANK(FILTER(VALUES(Prod[Name]), TRUE()), [Units]))",
    "EVALUATE ROW(\"a\", FIRSTNONBLANKVALUE(FILTER(VALUES(Prod[Name]), TRUE()), [Units]))",
    "EVALUATE ROW(\"a\", CLOSINGBALANCEMONTH([Units], Cal[Date], Sales[Qty] > 0))",
    "EVALUATE ROW(\"a\", CLOSINGBALANCEYEAR([Units], Cal[Date], Sales[Qty] > 0, \"6-30\"))",
    "EVALUATE ROW(\"a\", CLOSINGBALANCEYEAR([Units], Cal[Date], \"6-30\"))",
    "EVALUATE ROW(\"a\", TOTALYTD([Units], Cal[Date], Sales[Qty] > 0, \"6-30\"))",
    "EVALUATE ROW(\"a\", TOTALYTD([Units], Cal[Date], \"2-30\"))",
    "EVALUATE ROW(\"a\", TOTALYTD([Units], Cal[Date], \"nonsense\"))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], PARALLELPERIOD(Cal[Date], -1, DAY)))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], PARALLELPERIOD(Cal[Date], [Lines]-4, MONTH)))",
    "EVALUATE ROW(\"a\", COUNTROWS(TREATAS({1,2}, Prod[Cat], Prod[Name])))",
    "EVALUATE ROW(\"a\", COUNTROWS(TREATAS({1,2}, [Units])))",
    "EVALUATE ROW(\"a\", COUNTROWS(ALL([Units])))",
    "EVALUATE ROW(\"a\", COUNTROWS(ALL(Prod[Cat], Sales[Tag])))",
    "EVALUATE ROW(\"a\", COUNTROWS(ALLSELECTED([Units])))",
    "EVALUATE ROW(\"a\", COUNTROWS(UNION(Prod)))",
    "EVALUATE ROW(\"a\", COUNTROWS(EXCEPT(Prod, Prod, Prod)))",
    "EVALUATE ROW(\"a\", LOOKUPVALUE([Units], Prod[Cat], 1))",
    "EVALUATE ROW(\"a\", LOOKUPVALUE(Prod[Name], [Units], 1))",
    "EVALUATE ROW(\"a\", LOOKUPVALUE(Prod[Name], Prod[Id], 0, \"none\"))",
    "EVALUATE ROW(\"a\", LOOKUPVALUE(Prod[Name], Cat[Name], \"x\", \"none\"))",
    "EVALUATE ROW(\"a\", RANK.EQ(1, [Units]))",
    "EVALUATE ROW(\"a\", HASONEFILTER([Units]))",
    "EVALUATE ROW(\"a\", ISFILTERED([Units]))",
    "EVALUATE ROW(\"a\", ISCROSSFILTERED([Units]))",
    "EVALUATE ROW(\"a\", COUNTROWS(FILTERS([Units])))",
    "EVALUATE ROW(\"a\", SELECTEDVALUE([Units]))",
    "EVALUATE ROW(\"a\", SUMX(ADDCOLUMNS(Prod,\"@x\",1), SELECTEDVALUE([@x])))",
    "EVALUATE ROW(\"a\", ISINSCOPE([Units]))",
    "EVALUATE ROW(\"a\", RELATED([Units]))",
    "EVALUATE ROW(\"a\", CONTAINS(Prod, [Units], 1))",
    "EVALUATE ROW(\"a\", CONTAINS(Prod, Cat[Name], \"x\"))",
    "EVALUATE ROW(\"a\", CONTAINSROW(Prod, 1))",
    "EVALUATE ROW(\"a\", 1 IN Prod)",
    "EVALUATE ROW(\"a\", 1 IN [Units])",
    "EVALUATE ROW(\"a\", SUMX(Sales, SUMX(Sales, EARLIER(Sales[Qty], 1))))",
    "EVALUATE ROW(\"a\", SUMX(Sales, EARLIER(Sales[Qty], 1)))",
    "EVALUATE ROW(\"a\", SUMX(Prod, SUMX(Prod, EARLIER(Prod[Size], 1 + 0))))",
    "EVALUATE ROW(\"a\", ISSUBTOTAL([Units]))",
    "EVALUATE ROW(\"a\", ISSUBTOTAL(Prod[Cat]))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], TRUE()))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], [Units] > 1))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], Nothing[X] > 1))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], Prod[Nothing] > 1))",
    "EVALUATE ROW(\"a\", DATEDIFF(DATE(2020,1,1), DATE(2021,1,1), FORTNIGHT))",
    "EVALUATE ROW(\"a\", COUNTROWS(CURRENTGROUP()))",
    "EVALUATE GROUPBY(Sales, Sales[Tag], \"a\", COUNTX(CURRENTGROUP(), COUNTROWS(CURRENTGROUP())))",
    "EVALUATE ROW(\"a\", COUNTROWS(DETAILROWS([Units])))",
    "EVALUATE COLUMNSTATISTICS()",
    "EVALUATE ROW(\"a\", COUNTROWS(SELECTCOLUMNS(Prod, Prod[Cat], \"x\", 1)))",
    "EVALUATE ROW(\"a\", COUNTROWS(SELECTCOLUMNS(Prod, 1)))",
    "EVALUATE ROW(\"a\", COUNTROWS(TOPN(2, Prod)))",
    "EVALUATE ROW(\"a\", SUMX(TOPN(2, Prod, Prod[Price]), 1))",
    "EVALUATE ROW(\"a\", COUNTROWS(OFFSET(1, ALL(Prod[Cat]), ORDERBY(Sales[Tag]))))",
    "EVALUATE ROW(\"a\", ROWNUMBER(ALL(Prod[Cat]), ORDERBY(Cat[Name])))",
    "EVALUATE ROW(\"a\", COUNTROWS(DATESBETWEEN(Cal[Date], BLANK(), MAX(Sales[Date]))))",
    "EVALUATE ADDCOLUMNS(VALUES(Cal[Month]), \"a\", COUNTROWS(DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -[Lines], DAY)))",
    "EVALUATE ROW(\"a\", COUNTROWS(DATESYTD(FILTER(ALL(Cal[Date]), Cal[Date] < MAX(Sales[Date])))))",
    "EVALUATE ROW(\"a\", COUNTROWS(DATESYTD(SELECTCOLUMNS(Cal, \"d\", Cal[Date] + 1))))",
    "EVALUATE ROW(\"a\", COUNTROWS(DATESYTD(Cal)))",
    "EVALUATE ROW(\"a\", SUM(Sales[Nothing]))",
    "EVALUATE ROW(\"a\", SUM(Nothing[Qty]))",
    "EVALUATE ROW(\"a\", [Nothing])",
    "EVALUATE Nothing",
    "EVALUATE ROW(\"a\", COUNTROWS(Nothing))",
    "EVALUATE ROW(\"a\", NOTHING(1))",
    "EVALUATE ROW(\"a\", IFERROR(COUNTROWS(Nothing), 5))",
    "EVALUATE ROW(\"a\", LINEST(Sales[Qty], Sales[Weight]))",
    "EVALUATE LINEST([Units], Sales[Weight])",
    "EVALUATE ROW(\"a\", COUNTROWS(SUBSTITUTEWITHINDEX(ALL(Prod[Cat]), [Units], ALL(Prod[Cat]), Prod[Cat], ASC)))",
    "EVALUATE ROW(\"a\", COUNTROWS(GENERATE(Prod, FILTER(Sales, Sales[Prod] = Prod[Id]))))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], CROSSFILTER(Sales[Prod], Prod[Id], SIDEWAYS)))",
    "EVALUATE ROW(\"a\", CALCULATE([Units], USERELATIONSHIP(Sales[Qty], Cal[Date])))",
    "EVALUATE ROW(\"a\", PATHITEM(PATH(Prod[Id], Prod[Size]), 1))",
    "EVALUATE ROW(\"a\", FORMAT(1, \"0\", \"xx-XX\"))",
    "EVALUATE ROW(\"a\", CONVERT(1, NOTHING))",
    "EVALUATE ROW(\"a\", AVERAGE(Sales[Tag]))",
    "EVALUATE ROW(\"a\", COUNTROWS(NONVISUAL(Prod)))",
    "EVALUATE ROW(\"a\", CALCULATE(SUMX(Sales, RELATED(Cal[Month])), USERELATIONSHIP(Sales[Ship], Cal[Date])))",
    "EVALUATE ROW(\"a\", SUMX(Sales, CALCULATE(COUNTROWS(FILTER(Sales, RELATED(Cal[Month])=1)), USERELATIONSHIP(Sales[Ship], Cal[Date]))))",
    "EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Prod[Name]), ISONORAFTER(Prod[Name], MAX(Prod[Name]), DESC))))",
    "EVALUATE ROW(\"a\", COUNTROWS(FILTER(ALL(Prod[Name]), ISONORAFTER(Prod[Name], MAX(Prod[Name]), DESC))))",
    "EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Prod[Name]), Prod[Name] <= MAX(Prod[Name]))))",
    "EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Prod[Name]), Prod[Name] = \"\")))",
    "EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Prod[Name]), ISONORAFTER(Prod[Name], \"x\", DESC))))",
    "EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Prod[Name]), ISONORAFTER(Prod[Name], \"\", DESC))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"a\", CALCULATE(COUNTROWS(Prod), FILTER(ALLSELECTED(Prod), Prod[Id] <= MAX(Sales[Prod]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"a\", CALCULATE(COUNTROWS(Prod), FILTER(ALLSELECTED(Prod), Prod[Id] <= MAX(Sales[Prod]) || Prod[Id] <= MAX(Sales[Prod]))))",
    "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"a\", CALCULATE(COUNTROWS(Prod), FILTER(ALLSELECTED(Prod), Prod[Id] <= MAX(Sales[Prod]) || Prod[Id] <= MAX(Sales[Prod]))))",
    "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"a\", CALCULATE(COUNTROWS(Prod), FILTER(ALL(Prod), Prod[Id] <= MAX(Sales[Prod]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"v1\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] <= LASTDATE(Cal[Date]))))",
    "EVALUATE ADDCOLUMNS(VALUES(Cal[Year]), \"v1\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] <= LASTDATE(Cal[Date]))))",
    "EVALUATE ADDCOLUMNS(VALUES(Cal[Year]), \"v1\", CALCULATE(COUNTROWS(FILTER(ALL(Cal[Date]), Cal[Date] <= LASTDATE(Cal[Date])))))",
    "EVALUATE ADDCOLUMNS(VALUES(Cal[Year]), \"v1\", CALCULATE(LASTDATE(Cal[Date])))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"v1\", LASTDATE(Cal[Date]), \"n\", COUNTROWS(VALUES(Cal[Date])))",
    "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"a\", SUMX(Sales, Sales[Qty] * CURRENCY(Sales[Amount])))",
    "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"a\", SUMX(Sales, Sales[Qty] * CURRENCY(Sales[Amount])) / SUM(Sales[Qty]))",
    "EVALUATE ROW(\"a\", CONCATENATEX(Sales, Sales[Qty], \",\", SWITCH(MOD(Sales[Qty], 5), 0, \"a\" & Sales[Qty], 1, BLANK(), Sales[Qty])))",
    "EVALUATE ROW(\"a\", MAXX(Sales, SWITCH(MOD(Sales[Qty], 5), 0, \"a\" & Sales[Qty], 1, BLANK(), Sales[Qty])))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= [Lines])))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= CALCULATE(COUNTROWS(Sales)))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= CALCULATE(MAX(Sales[Qty])))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= SUMX(VALUES(Prod[Cat]), [Units]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] = SUMX(Prod, CALCULATE(COUNTROWS(Sales))))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), Sales[Qty] <= [Lines]))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), Sales[Qty] <= CALCULATE(MAX(Sales[Qty]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), Cal[Date] = LASTDATE(Cal[Date])))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), Cal[Date] = FIRSTDATE(Cal[Date])))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] = ENDOFMONTH(Cal[Date]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] >= FIRSTNONBLANK(Cal[Date], [Units]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] >= LASTNONBLANK(Cal[Date], CALCULATE([Units])))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] >= LASTNONBLANKVALUE(Cal[Date], [Units]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= RANKX(ALL(Prod[Cat]), [Units]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= TOTALYTD(COUNTROWS(Sales), Cal[Date]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= COUNTROWS(RELATEDTABLE(Sales)))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= COUNTROWS(CALCULATETABLE(Sales)))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= CLOSINGBALANCEMONTH(COUNTROWS(Sales), Cal[Date]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= IF(TRUE(), [Lines]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= COUNTROWS(FILTER(Sales, [Units] > 2)))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= COUNTROWS(FILTER(Sales, Sales[Qty] > EARLIER(Sales[Qty]))))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] <= MAXX(DATESMTD(Cal[Date]), Cal[Date]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] <= MAXX(DATEADD(Cal[Date], -1, MONTH), Cal[Date]))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= COUNTROWS(SUMMARIZECOLUMNS(Prod[Cat], \"x\", [Units])))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= COUNTROWS(ADDCOLUMNS(VALUES(Prod[Cat]), \"x\", [Units])))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Prod[Name]), Prod[Name] <= SELECTEDVALUE(Prod[Name], \"x\"))))",
    "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Prod[Name]), Prod[Name] = CONCATENATEX(VALUES(Prod[Name]), Prod[Name]))))",
];
