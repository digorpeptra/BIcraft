//! What the Desktop session asks: each question in DAX with the answer BIcraft gives today, the
//! other answers foreseen, and what each would mean for BIcraft.
//! Role: create query (oracle)

use serde_json::{Value, json};

use super::Needed;

/// One question. `ask` gives a text, so that a table of all of them can be copied from a grid; or,
/// when `alone`, it is a whole query whose own answer, or refusal, is what is looked at.
pub struct Question {
    pub id: &'static str,
    pub needed: Needed,
    pub about: &'static str,
    pub ask: String,
    pub alone: bool,
    /// BIcraft's answer today; the test asks it again.
    pub ours: &'static str,
    /// Other answers and what each means.
    pub others: &'static [(&'static str, &'static str)],
}

/// The answer of a query that the engine refuses.
pub const REFUSED: &str = "(refused)";

/// A whole number as text, a blank told apart from 0.
fn num(e: &str) -> String {
    shown(e, "0")
}

/// A number to the second decimal.
fn dec(e: &str) -> String {
    shown(e, "0.00")
}

fn shown(e: &str, format: &str) -> String {
    format!("(VAR x = {e} RETURN IF(ISBLANK(x), \"(blank)\", FORMAT(x, \"{format}\", \"en-US\")))")
}

/// A number, or `(error)` where the engine gives one.
fn tried(e: &str) -> String {
    format!("IFERROR({}, \"(error)\")", num(e))
}

/// A date and time as text.
fn date(e: &str) -> String {
    shown(e, "yyyy-mm-dd hh:nn:ss")
}

/// `name=value` for each row of `rows`, in the order of `by`.
fn list(rows: &str, name: &str, value: &str, by: &str) -> String {
    format!("COALESCE(CONCATENATEX({rows}, {name} & \"=\" & {value}, \" \", {by}, ASC), \"(no row)\")")
}

fn q(
    id: &'static str,
    needed: Needed,
    about: &'static str,
    ask: String,
    ours: &'static str,
    others: &'static [(&'static str, &'static str)],
) -> Question {
    Question {
        id,
        needed,
        about,
        ask,
        alone: false,
        ours,
        others,
    }
}

fn alone(
    id: &'static str,
    needed: Needed,
    about: &'static str,
    ask: &str,
    ours: &'static str,
    others: &'static [(&'static str, &'static str)],
) -> Question {
    Question {
        id,
        needed,
        about,
        ask: ask.to_string(),
        alone: true,
        ours,
        others,
    }
}

/// The questions of the project, those needed before the release first.
pub fn all() -> Vec<Question> {
    let mut all = release();
    all.extend(good());
    all
}

fn release() -> Vec<Question> {
    use Needed::Release;
    let left = "CALCULATE([Stay count], USERELATIONSHIP(Stays[Leave], Cal[Day]))";
    let by_month = |m: &str| {
        list(
            &format!(
                "ADDCOLUMNS(CALCULATETABLE(VALUES(Cal[Month]), Cal[Year] = 2025), \"v\", CALCULATE({m}, Cal[Year] = 2025))"
            ),
            "Cal[Month]",
            &num("[v]"),
            "Cal[Month]",
        )
    };
    vec![
        q("G742-days", Release, "Days listed when only the inactive relationship has a row without a match",
            num("COUNTROWS(VALUES(Cal[Day]))"), "732",
            &[("731", "an inactive relationship gives no blank member: undo G687")]),
        q("G742-all", Release, "Rows of ALL(Cal) in the same case", num("COUNTROWS(ALL(Cal))"), "732",
            &[("731", "ALL leaves the blank row out here")]),
        q("G742-snowflake", Release, "Years listed one table further", num("COUNTROWS(VALUES(Years[Year]))"), "3",
            &[("2", "the blank member goes no further than the calendar"), ("3", "the blank member goes on to the next table")]),
        q("G742-one-to-one", Release, "Notes listed across a one-to-one relationship", num("COUNTROWS(VALUES(DayNote[Note]))"), "2",
            &[("1", "the blank member does not cross"), ("2", "the blank member crosses")]),
        q("G742-by-month", Release, "Departures by month of the calendar, the blank month included",
            list(&format!("FILTER(SUMMARIZECOLUMNS(Cal[Month], \"v\", {left}), TRUE())"), "Cal[Month]", &num("[v]"), "Cal[Month]"), "=2 1=1 2=1 3=1",
            &[("1=1 2=1 3=1", "no row for the departures outside the calendar")]),
        q("G742-until", Release, "Departures up to a day: is the stay that has not ended counted",
            num("CALCULATE([Stay count], USERELATIONSHIP(Stays[Leave], Cal[Day]), Cal[Day] <= DATE(2025, 6, 30))"), "5",
            &[("3", "the stay without a departure is not counted"), ("4", "the stay without a departure is counted"), ("5", "both stays outside the calendar are counted")]),
        q("G771-pairs", Release, "Pairs kept by a filter on pairs across a many-to-many relationship",
            list("SUMMARIZECOLUMNS(Answers[Channel], Panel[Label], TREATAS({(\"web\", \"P0\"), (\"phone\", \"P1\")}, Answers[Channel], Panel[Label]), \"n\", COUNTROWS(Answers))",
                "Answers[Channel] & \"/\" & Panel[Label]", &num("[n]"), "Answers[Channel] & Panel[Label]"), "phone/P0=1 phone/P1=2 web/P0=2 web/P1=1",
            &[("phone/P1=2 web/P0=2", "only the pairs of the filter: correct G771"),
              ("phone/P0=1 phone/P1=2 web/P0=2 web/P1=1", "every pair some row meets: close G771")]),
        q("G771-count", Release, "Rows left by the same filter in CALCULATE",
            num("CALCULATE(COUNTROWS(Answers), TREATAS({(\"web\", \"P0\"), (\"phone\", \"P1\")}, Answers[Channel], Panel[Label]))"), "4",
            &[("4", "every row meets one pair")]),
        q("G893-categories", Release, "Rows of a one-to-one table turned into filters, one without a product",
            num("SUMX(Info, CALCULATE(COUNTROWS(VALUES(Cat[Name]))))"), "3",
            &[("2", "the row without a product shows no category: the general evaluator is right"),
              ("3", "it shows the blank category: the storage engine is right"),
              ("5", "it shows every category")]),
        q("G893-grades", Release, "The least product of each grade, a grade having no product",
            list("ADDCOLUMNS(VALUES(Info[Grade]), \"v\", CALCULATE(MINX(VALUES(Prod[Id]), CALCULATE(SUM(Info[Id])))))",
                "Info[Grade]", &num("[v]"), "Info[Grade]"), "=(blank) A=1 B=2 C=5",
            &[("=(blank) A=1 B=2 C=5", "the blank product is one of the values: the storage engine is right"),
              ("=(blank) A=1 B=2 C=(blank)", "it is not: the general evaluator is right")]),
        // alone: BIcraft's answer changes where ALLSELECTED is written in the same query
        alone("G924-window", Release, "A window that names no relation, inside an iterator over 2 of 5 values",
            "EVALUATE ROW(\"v\", FORMAT(SUMX(FILTER(VALUES(Nums[N]), Nums[N] < 3), COUNTROWS(WINDOW(1, ABS, -1, ABS, ORDERBY(Nums[N])))), \"0\"))", "10",
            &[("10", "it goes over all the values"), ("4", "it goes over the iterator's values: correct G924")]),
        q("G924-named", Release, "The same with ALLSELECTED written beside it",
            num("SUMX(FILTER(VALUES(Nums[N]), Nums[N] < 3), COUNTROWS(WINDOW(1, ABS, -1, ABS, ALLSELECTED(Nums[N]), ORDERBY(Nums[N]))))"), "4",
            &[("10", "ALLSELECTED goes over all the values here"), ("4", "ALLSELECTED goes over the iterator's values")]),
        q("G892-blank-name", Release, "What ALLEXCEPT leaves of a product without a name, beside sales without a product",
            num("SUMX(Prod, CALCULATE(COUNT(Sales[Qty]), ALLEXCEPT(Prod, Prod[Name])))"), "6",
            &[("6", "the sales without a product are left out: the evaluator is right"),
              ("7", "they are counted, as with a written filter: correct G892")]),
        q("G822-year-before", Release, "A half-year total read a year before, by month",
            by_month("[First half YTD, year before]"), "1=(blank) 2=1 3=1 4=1 5=3 6=3 7=(blank) 8=(blank) 9=(blank) 10=(blank) 11=(blank) 12=(blank)",
            &[]),
        q("G907-new", Release, "New products by month, the first sale of each being in that month or later",
            by_month("COUNTROWS(FILTER(VALUES(Sales[Prod]), CALCULATE(MIN(Sales[Day]), ALL(Cal)) >= MIN(Cal[Day])))"), "1=(blank) 2=1 3=(blank) 4=(blank) 5=(blank) 6=1 7=(blank) 8=(blank) 9=(blank) 10=(blank) 11=(blank) 12=(blank)",
            &[]),
        q("G778-grades", Release, "Grades under a filter on a measure, one product sold having no grade",
            list("SUMMARIZECOLUMNS(Info[Grade], \"v\", [Units])", "Info[Grade]", &num("[v]"), "Info[Grade]"), "=19 A=7 B=2",
            &[]),
        q("G871-hour", Release, "The hour of 13:59:59.7",
            num("HOUR(TIME(13, 59, 59) + 0.7 / 86400)"), "14",
            &[("13", "the fraction is cut: correct G871"), ("14", "the moment is rounded: FORMAT is the one to look at")]),
        q("G871-column", Release, "Hour, minute, second and FORMAT of the same moment in a column",
            "(VAR t = MAX(Moments[At]) RETURN HOUR(t) & \":\" & MINUTE(t) & \":\" & SECOND(t) & \" \" & FORMAT(t, \"hh:nn:ss\"))".into(), "14:0:0 13:59:59",
            &[("13:59:59 13:59:59", "all cut: correct G871"), ("14:0:0 14:00:00", "all round: correct FORMAT")]),
        alone("G820", Release, "A fixed decimal total past its largest number",
            "EVALUATE ROW(\"v\", FORMAT(SUMX(Big, Big[Whole] * Big[Cur]), \"0\"))", "(refused)",
            &[("1000000000000000", "the total is a decimal number: correct G820"),
              ("-844674407370955", "the total goes round: decide what to show")]),
        alone("G869", Release, "A renamed column read beside the column it comes from: rows",
            "EVALUATE\nVAR p = SUMMARIZECOLUMNS(Cat[Name], \"n\", COUNTROWS(Cat))\nRETURN ROW(\"v\", FORMAT(COUNTROWS(GENERATE(SELECTCOLUMNS(p, \"h\", Cat[Name]), FILTER(p, Cat[Name] = [h]))), \"0\"))", "2",
            &[("2", "each row beside itself: as corrected"), ("4", "every row beside every other: G869 is to be opened again")]),
        alone("G888", Release, "Columns of a GENERATE without a row (look at the headers)",
            "EVALUATE GENERATE(FILTER(VALUES(Cat[Name]), FALSE()), ROW(\"n\", Cat[Name]))", "columns: Cat[Name]",
            &[("columns: Cat[Name]", "the second table's columns are lost: as here"),
              ("columns: Cat[Name], [n]", "every column is given: correct G888")]),
        alone("G914", Release, "Ranks of two amounts a ten-thousandth apart, near 9 x 10^13",
            "EVALUATE\nVAR t = ADDCOLUMNS(FILTER(VALUES(Nums[N]), Nums[N] <= 3), \"a\", CURRENCY(90000000000000) + CURRENCY(SWITCH(Nums[N], 1, 0.0002, 2, 0.0001, -1)))\nRETURN ROW(\"v\", CONCATENATEX(ADDCOLUMNS(t, \"r\", RANK(SKIP, t, ORDERBY([a], DESC)), \"x\", RANKX(t, [a])), Nums[N] & \"=\" & [r] & \"/\" & [x], \" \", Nums[N], ASC))", "1=1/1 2=1/1 3=3/3",
            &[("1=1/1 2=2/2 3=3/3", "different amounts have different ranks, in both"),
              ("1=1/1 2=2/1 3=3/3", "in RANK alone"), ("1=1/1 2=1/1 3=3/3", "in neither")]),
        alone("G967", Release, "ROWNUMBER over a table written in the query, whose columns come from no table of the model",
            "EVALUATE\nVAR t = {30, 10, 20}\nRETURN ROW(\"v\", CONCATENATEX(ADDCOLUMNS(t, \"r\", ROWNUMBER(t, ORDERBY([Value], ASC))), [Value] & \"=\" & [r], \" \", [Value], ASC))", "10= 20= 30=",
            &[("10=1 20=2 30=3", "the rows are numbered: correct G967"),
              ("10= 20= 30=", "blank, as here: say why to the reader"),
              ("(refused)", "refused, as OFFSET is here: refuse it too")]),
    ]
}

fn good() -> Vec<Question> {
    use Needed::Good;
    let culture = |tag: &str| {
        format!(
            "FORMAT(-1234567.25, \"#,0.00\", \"{tag}\") & \" | \" & FORMAT(DATE(2025, 3, 1), \"Short Date\", \"{tag}\")"
        )
    };
    vec![
        q("G560-average", Good, "Of 30 products at 0.1, those tied for the best AVERAGE",
            num("COUNTROWS(TOPN(1, VALUES(Prices[Item]), CALCULATE(AVERAGE(Prices[Price])), DESC))"), "4",
            &[("30", "all tie: the average is exact, correct G560")]),
        q("G560-averagex", Good, "The same with AVERAGEX",
            num("COUNTROWS(TOPN(1, VALUES(Prices[Item]), CALCULATE(AVERAGEX(Prices, Prices[Price])), DESC))"), "30", &[]),
        q("G656-average", Good, "An average of amounts where an IF takes a whole number, divided by 7",
            "FORMAT(AVERAGEX(Mixed, IF(Mixed[Id] = 1, Mixed[Whole], Mixed[Cur])) / 7, \"0.000000\", \"en-US\")".into(), "0.357143",
            &[("0.357143", "the average is a decimal number"), ("0.357100", "the average is a fixed decimal number")]),
        q("G545-no-blank-row", Good, "ALLNOBLANKROW as a filter: are sales without a product left out",
            num("CALCULATE([Units], ALLNOBLANKROW(Prod))"), "28",
            &[("23", "they are left out"), ("28", "they are kept, as with ALL")]),
        q("G611-blank-date", Good, "A blank date plus one", date("CALCULATE(MAX(Sales[Day]), Sales[Qty] > 100) + 1"), "1899-12-31 00:00:00", &[]),
        q("G584-dates", Good, "Year, month, hour and next month of a blank",
            format!("{} & \" \" & {} & \" \" & {} & \" \" & {}", num("YEAR(BLANK())"), num("MONTH(BLANK())"), num("HOUR(BLANK())"), date("EDATE(BLANK(), 1)")), "(blank) (blank) (blank) (blank)",
            &[("1899 12 0 1900-01-30 00:00:00", "a blank is read as December 30, 1899")]),
        q("G584-numbers", Good, "ROUND, SQRT and MOD of a blank",
            format!("{} & \" \" & {} & \" \" & {}", num("ROUND(BLANK(), 0)"), num("SQRT(BLANK())"), num("MOD(BLANK(), 3)")), "(blank) (blank) (blank)",
            &[("0 0 0", "a blank counts as 0 there")]),
        q("G584-deviations", Good, "STDEV.S, STDEV.P, VAR.S and VAR.P of one row",
            format!("{} & \" \" & {} & \" \" & {} & \" \" & {}", tried("CALCULATE(STDEV.S(Sales[Qty]), Sales[Qty] = 1)"), tried("CALCULATE(STDEV.P(Sales[Qty]), Sales[Qty] = 1)"),
                tried("CALCULATE(VAR.S(Sales[Qty]), Sales[Qty] = 1)"), tried("CALCULATE(VAR.P(Sales[Qty]), Sales[Qty] = 1)")), "(blank) 0 (blank) 0",
            &[("(error) (error) (error) (error)", "an error, as the page says")]),
        q("G584-switch", Good, "SWITCH between 0 and a blank",
            "SWITCH(0, BLANK(), \"blank\", \"other\") & \" \" & SWITCH(BLANK(), 0, \"zero\", \"other\")".into(), "other other",
            &[("blank zero", "SWITCH takes 0 and a blank for equal")]),
        q("G584-rounding", Good, "ROUND(1.005, 2), ROUNDUP(0.07, 2), ROUNDDOWN(0.29, 2), FLOOR(0.3, 0.1), QUOTIENT(0.6, 0.2)",
            format!("{} & \" \" & {} & \" \" & {} & \" \" & {} & \" \" & {}", dec("ROUND(1.005, 2)"), dec("ROUNDUP(0.07, 2)"), dec("ROUNDDOWN(0.29, 2)"), dec("FLOOR(0.3, 0.1)"), dec("QUOTIENT(0.6, 0.2)")), "1.00 0.07 0.29 0.30 2.00",
            &[("1.00 0.08 0.28 0.20 2.00", "the engine goes by the binary value everywhere"), ("1.01 0.07 0.29 0.30 3.00", "the engine goes by the digits written everywhere")]),
        q("G571-holes", Good, "SAMEPERIODLASTYEAR over days that do not follow each other",
            tried("COUNTROWS(CALCULATETABLE(SAMEPERIODLASTYEAR(Cal[Day]), Cal[Year] = 2025, Cal[Month] IN {1, 3}))"), "62",
            &[("(error)", "Desktop refuses it, as its page says: warn in the report checks")]),
        q("G571-february", Good, "DATESINPERIOD from February 28, a month back",
            num("COUNTROWS(DATESINPERIOD(Cal[Day], DATE(2025, 2, 28), -1, MONTH))"), "28",
            &[("28", "from February 1"), ("31", "from January 29")]),
        q("G571-leap", Good, "A year ending on 2/28 in a leap year: days to date on March 15",
            num("COUNTROWS(CALCULATETABLE(DATESYTD(Cal[Day], \"2/28\"), Cal[Day] = DATE(2024, 3, 15)))"), "16",
            &[("15", "February 29 closes the year before"), ("16", "February 29 opens the year")]),
        q("G526-seconds", Good, "Seconds between 0.4 s and 1.6 s past midnight",
            num("DATEDIFF(DATE(2025, 1, 1) + 0.4 / 86400, DATE(2025, 1, 1) + 1.6 / 86400, SECOND)"), "1",
            &[("1", "the boundaries crossed are counted"), ("2", "the moments are rounded first")]),
        q("G772-order", Good, "The sum of 10^16, 1 and -10^16",
            num("SUMX({1E16, 1, -1E16}, [Value])"), "1",
            &[("0", "each step is rounded"), ("1", "the sum is rounded once")]),
        q("G442-rate", Good, "RATE where the default guess does not converge",
            "IFERROR(FORMAT(RATE(360, -1000, 100000), \"0.000000\", \"en-US\"), \"(error)\")".into(), "(error)",
            &[("0.009689", "it converges there: correct G442"), ("(error)", "it stops there too")]),
        q("G841-gl", Good, "Thousands and dates of Galician", culture("gl-ES"), "-1.234.567,25 | 01/03/2025", &[]),
        q("G841-ch", Good, "Thousands and dates of the French of Switzerland", culture("fr-CH"), "-1\u{202f}234\u{202f}567,25 | 01.03.2025", &[]),
        q("G516-sa", Good, "Thousands and dates of Saudi Arabia", culture("ar-SA"), "-1,234,567.25 | 1/3/2025", &[]),
        q("G516-ma", Good, "Thousands and dates of Morocco", culture("ar-MA"), "-1.234.567,25 | 1/3/2025", &[]),
        q("G516-il", Good, "Thousands and dates of Israel", culture("he-IL"), "-1,234,567.25 | 1.3.2025", &[]),
    ]
}

/// The questions asked under the role `Reader`, by the measure `Ask[Answer]` in a table.
pub fn under_a_role() -> Vec<Question> {
    use Needed::Release;
    let r = |id, about, ask, ours, others| q(id, Release, about, ask, ours, others);
    vec![
        r(
            "G901-seen",
            "Sales seen by the role, one",
            num("COUNTROWS(RSales)"),
            "1",
            &[],
        ),
        r(
            "G901-listed",
            "Categories of products listed, the product sold having no row in its one-to-one partner",
            num("COUNTROWS(VALUES(RProd[Cat]))"),
            "(blank)",
            &[("1", "the product sold is listed"), ("(blank)", "none is")],
        ),
        r(
            "G901-sum",
            "The sum over those categories",
            num("SUMX(VALUES(RProd[Cat]), CALCULATE(SUM(RSales[Qty])))"),
            "(blank)",
            &[
                ("4", "the sale is added: right only if G901-listed is 1"),
                ("(blank)", "nothing is listed, nothing is added: correct G901"),
            ],
        ),
        r(
            "G872-categories",
            "The largest quantity of a product, by category",
            list(
                "ADDCOLUMNS(VALUES(RCat[Name]), \"v\", MAXX(VALUES(RProd[Name]), CALCULATE(MAX(RSales[Qty]))))",
                "RCat[Name]",
                &num("[v]"),
                "RCat[Name]",
            ),
            "=(blank) Bikes=(blank) Hats=(blank)",
            &[],
        ),
        r(
            "G872-rows",
            "The rows of a product, in the whole",
            num("MAXX(VALUES(RProd[Name]), CALCULATE(COUNTROWS(RSales)))"),
            "(blank)",
            &[
                ("1", "the product sold has a row: the fast path is right"),
                ("(blank)", "no product is listed: the general evaluator is right"),
            ],
        ),
        r(
            "G742-role",
            "Departures counted when the role sees January and February",
            num("[Left]"),
            "3",
            &[
                ("5", "as without the role"),
                ("2", "the departures of the two months alone"),
            ],
        ),
        r(
            "G742-role-days",
            "Days of the calendar listed then, by year",
            list(
                "ADDCOLUMNS(VALUES(Years[Year]), \"v\", CALCULATE(COUNTROWS(VALUES(Cal[Day]))))",
                "Years[Year]",
                &num("[v]"),
                "Years[Year]",
            ),
            "=1 2024=60 2025=59",
            &[
                ("2024=60 2025=59", "no blank day"),
                ("=1 2024=60 2025=59", "the blank day is listed under the role too"),
            ],
        ),
    ]
}

/// The rows of the table `Ask`.
pub fn role_ids() -> String {
    let ids: Vec<String> = under_a_role()
        .iter()
        .map(|q| format!("{{\"{}\"}}", q.id))
        .collect();
    ids.join(", ")
}

/// The measure that answers each row of `Ask`.
pub fn role_measure() -> String {
    let cases: Vec<String> = under_a_role()
        .iter()
        .map(|q| format!("    \"{}\", {}", q.id, q.ask))
        .collect();
    format!("SWITCH(\n    SELECTEDVALUE(Ask[Id]),\n{}\n)", cases.join(",\n"))
}

/// One query for the questions that are not `alone`, one row and one line each.
pub fn together(questions: &[Question], needed: Needed) -> String {
    let rows: Vec<String> = questions
        .iter()
        .filter(|q| q.needed == needed && !q.alone)
        .map(|q| format!("    (\"{}\", {})", q.id, q.ask))
        .collect();
    format!(
        "EVALUATE SELECTCOLUMNS({{\n{}\n}}, \"Id\", [Value1], \"Answer\", [Value2])\n",
        rows.join(",\n")
    )
}

/// The large file's columns, and its new customers counted by day: the way that was wrong needs
/// that many. `FORMAT` writes 15 digits, so the sum of the codes, of 16, is asked by its remainder.
pub fn large() -> Question {
    let days = "ADDCOLUMNS(VALUES(Calendar[Day]), \"v\", [New customers])";
    Question {
        id: "large",
        needed: Needed::Release,
        about: "Sums of every column of the large file, and its new customers by day",
        ask: format!(
            "EVALUATE\nVAR d = {days}\nRETURN SELECTCOLUMNS({{\n    (\"lines\", FORMAT([Lines], \"0\")),\n    (\"codes\", FORMAT(MOD([Codes], 1000000007), \"0\")),\n    \
             (\"weights\", FORMAT(SUM(Ledger[Weight]), \"0\")),\n    (\"texts\", FORMAT(DISTINCTCOUNT(Ledger[Ref]), \"0\")),\n    \
             (\"last-text\", MAX(Ledger[Ref])),\n    (\"G907-sum\", FORMAT(SUMX(d, [v]), \"0\")),\n    \
             (\"G907-days\", FORMAT(SUMX(d, [v] * INT(Calendar[Day] - DATE(2021, 1, 1))), \"0\"))\n}}, \"Id\", [Value1], \"Answer\", [Value2])\n"
        ),
        alone: true,
        ours: "",
        others: &[],
    }
}

/// The queries for `oracles/interaction-oracle/replay.ps1`: every question by itself, so that one
/// refused does not take the others with it.
pub fn for_replay(questions: &[Question]) -> Value {
    questions
        .iter()
        .map(|q| {
            if q.alone {
                json!(q.ask)
            } else {
                json!(format!("EVALUATE ROW(\"{}\", {})", q.id, q.ask))
            }
        })
        .collect()
}

/// What an answer means.
pub fn meaning(q: &Question, answer: &str) -> String {
    let same = answer == q.ours;
    let known = q.others.iter().find(|(a, _)| *a == answer).map(|(_, m)| *m);
    match (same, known) {
        (true, Some(m)) => format!("as BIcraft: {m}"),
        (true, None) => "as BIcraft: nothing to change".into(),
        (false, Some(m)) => format!("not as BIcraft ({}): {m}", q.ours),
        (false, None) => format!(
            "not as BIcraft ({}), nor as foreseen: write it in the gap",
            q.ours
        ),
    }
}
