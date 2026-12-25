//! Every function of the DAX catalogue (`bicraft_dax::all_functions`) called once by
//! `dax.evaluate`, so that the list of those it refuses is measured and not remembered: a function
//! added to the catalogue without a call here, a function of [`REFUSED`] that is evaluated, or one
//! refused that is not in it, fails the test. The same calls are given to the row-by-row evaluator
//! (`Compiler`), whose functions the general evaluator must all have.

use std::collections::BTreeMap;

use bicraft_dax::ast::Expr;
use serde_json::{Value, json};

use super::super::{Compiler, Env as RowEnv};
use crate::Session;

/// Functions refused, and why (`docs/formats/dax-functions.md`, "Functions refused").
const REFUSED: &[(&str, &str)] = &[
    (
        "AMORDEGRC",
        "its page does not say how the amounts of its periods are rounded",
    ),
    (
        "APPROXIMATEDISTINCTCOUNT",
        "the engine sends it to a DirectQuery source, and refuses it elsewhere",
    ),
    (
        "EXTERNALMEASURE",
        "it reads a measure of another model, through a live connection",
    ),
    (
        "INFO.ATTRIBUTEHIERARCHIES",
        "how the engine stores a loaded model",
    ),
    (
        "INFO.ATTRIBUTEHIERARCHYSTORAGES",
        "how the engine stores a loaded model",
    ),
    (
        "INFO.CALCDEPENDENCY",
        "the engine's own analysis of what depends on what",
    ),
    ("INFO.CATALOGS", "the databases of a server"),
    (
        "INFO.COLUMNPARTITIONSTORAGES",
        "how the engine stores a loaded model",
    ),
    ("INFO.COLUMNSTORAGES", "how the engine stores a loaded model"),
    (
        "INFO.CSDLMETADATA",
        "a document the engine writes for its clients",
    ),
    (
        "INFO.DELTATABLEMETADATASTORAGES",
        "how the engine stores a loaded model",
    ),
    (
        "INFO.DEPENDENCIES",
        "the engine's own analysis of what depends on what",
    ),
    ("INFO.DICTIONARYSTORAGES", "how the engine stores a loaded model"),
    (
        "INFO.FUNCTIONS",
        "the engine's own list of functions, MDX ones included",
    ),
    (
        "INFO.GENERALSEGMENTMAPSEGMENTMETADATASTORAGES",
        "how the engine stores a loaded model",
    ),
    ("INFO.HIERARCHYSTORAGES", "how the engine stores a loaded model"),
    ("INFO.PARQUETFILESTORAGES", "how the engine stores a loaded model"),
    ("INFO.PARTITIONSTORAGES", "how the engine stores a loaded model"),
    ("INFO.PROPERTIES", "the properties of a connection to a server"),
    (
        "INFO.RELATIONSHIPINDEXSTORAGES",
        "how the engine stores a loaded model",
    ),
    (
        "INFO.RELATIONSHIPSTORAGES",
        "how the engine stores a loaded model",
    ),
    ("INFO.SEGMENTMAPSTORAGES", "how the engine stores a loaded model"),
    ("INFO.SEGMENTSTORAGES", "how the engine stores a loaded model"),
    ("INFO.STORAGEFILES", "how the engine stores a loaded model"),
    ("INFO.STORAGEFOLDERS", "how the engine stores a loaded model"),
    ("INFO.STORAGETABLECOLUMNS", "how the engine stores a loaded model"),
    (
        "INFO.STORAGETABLECOLUMNSEGMENTS",
        "how the engine stores a loaded model",
    ),
    ("INFO.STORAGETABLES", "how the engine stores a loaded model"),
    ("INFO.TABLESTORAGES", "how the engine stores a loaded model"),
    ("NATURALJOINUSAGE", "it has no page in the public reference"),
    (
        "SAMPLECARTESIANPOINTSBYCOVER",
        "its page does not say which points it keeps",
    ),
    (
        "TEXTCONTAINS",
        "it reads the engine's full-text index of a column",
    ),
    (
        "TEXTSIMILARITY",
        "it reads the engine's full-text index of a column",
    ),
    (
        "USEROBJECTID",
        "it is the reader's identifier in Microsoft Entra ID",
    ),
];

/// Functions the row-by-row evaluator computes too (its fast path over one table).
const ROW_BY_ROW: &[&str] = &[
    "AND",
    "AVERAGE",
    "AVERAGEX",
    "BLANK",
    "CALCULATE",
    "COALESCE",
    "COUNT",
    "COUNTA",
    "COUNTAX",
    "COUNTBLANK",
    "COUNTROWS",
    "COUNTX",
    "DISTINCTCOUNT",
    "DISTINCTCOUNTNOBLANK",
    "DIVIDE",
    "FALSE",
    "FILTER",
    "IF",
    "IF.EAGER",
    "ISBLANK",
    "MAX",
    "MAXX",
    "MEDIAN",
    "MIN",
    "MINX",
    "NOT",
    "OR",
    "RELATED",
    "STDEV.P",
    "STDEV.S",
    "SUM",
    "SUMX",
    "SWITCH",
    "TRUE",
    "VAR.P",
    "VAR.S",
];

/// The table a visual calculation's sample adds its column to.
const SHAPE: &str = "DEFINE VAR c = SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Cal[Quarter], \"T\"), \"S\", [Q]) \
     VAR i = SELECTCOLUMNS(c, \"Quarter\", Cal[Quarter], \"T\", [T], \"S\", [S]) \
     TABLE 'V' = i WITH VISUAL SHAPE AXIS ROWS GROUP [Quarter] TOTAL [T] ORDER BY [Quarter] ASC \
     DENSIFY \"D\" COLUMN 'V'[x] = ";

/// One call per function: a scalar expression, a query (`EVALUATE …`, `DEFINE …`), or the
/// expression of a visual calculation (after `@`).
#[rustfmt::skip]
const CALLS: &[(&str, &str)] = &[
    ("ABS", "ABS(0.5)"),
    ("ACCRINT", "ACCRINT(DATE(2007, 3, 1), DATE(2008, 8, 31), DATE(2008, 5, 1), 0.1, 1000, 2, 0)"),
    ("ACCRINTM", "ACCRINTM(DATE(2008, 4, 1), DATE(2008, 6, 15), 0.1, 1000, 3)"),
    ("ACOS", "ACOS(0.5)"),
    ("ACOSH", "ACOSH(1.5)"),
    ("ACOT", "ACOT(0.5)"),
    ("ACOTH", "ACOTH(2)"),
    ("ADDCOLUMNS", r#"EVALUATE ADDCOLUMNS(Emp, "x", 1)"#),
    ("ADDMISSINGITEMS", r#"EVALUATE ADDMISSINGITEMS(Cal[Year], SUMMARIZECOLUMNS(Cal[Year], "x", [Q]), Cal[Year])"#),
    ("ALL", "EVALUATE ALL(Emp)"),
    ("ALLCROSSFILTERED", "CALCULATE([Q], ALLCROSSFILTERED(Stock))"),
    ("ALLEXCEPT", "CALCULATE([Q], ALLEXCEPT(Cal, Cal[Year]))"),
    ("ALLNOBLANKROW", "EVALUATE ALLNOBLANKROW(Emp)"),
    ("ALLSELECTED", "EVALUATE ALLSELECTED(Emp)"),
    ("AMORDEGRC", "AMORDEGRC(2400, DATE(2008, 8, 19), DATE(2008, 12, 31), 300, 1, 0.15, 1)"),
    ("AMORLINC", "AMORLINC(2400, DATE(2008, 8, 19), DATE(2008, 12, 31), 300, 1, 0.15, 1)"),
    ("AND", "AND(TRUE, FALSE)"),
    ("APPROXIMATEDISTINCTCOUNT", "APPROXIMATEDISTINCTCOUNT(Stock[Qty])"),
    ("ASIN", "ASIN(0.5)"),
    ("ASINH", "ASINH(0.5)"),
    ("ATAN", "ATAN(0.5)"),
    ("ATANH", "ATANH(0.5)"),
    ("AVERAGE", "AVERAGE(Stock[Qty])"),
    ("AVERAGEA", "AVERAGEA(Stock[Qty])"),
    ("AVERAGEX", "AVERAGEX(Stock, Stock[Qty])"),
    ("BETA.DIST", "BETA.DIST(0.5, 8, 10, TRUE)"),
    ("BETA.INV", "BETA.INV(0.5, 8, 10)"),
    ("BITAND", "BITAND(7, 2)"),
    ("BITLSHIFT", "BITLSHIFT(7, 2)"),
    ("BITOR", "BITOR(7, 2)"),
    ("BITRSHIFT", "BITRSHIFT(7, 2)"),
    ("BITXOR", "BITXOR(7, 2)"),
    ("BLANK", "BLANK()"),
    ("CALCULATE", "CALCULATE(SUM(Stock[Qty]))"),
    ("CALCULATETABLE", "EVALUATE CALCULATETABLE(Emp, Emp[Id] = 1)"),
    ("CALENDAR", "EVALUATE CALENDAR(DATE(2024, 5, 3), DATE(2024, 5, 3))"),
    ("CALENDARAUTO", "EVALUATE CALENDARAUTO()"),
    ("CEILING", "CEILING(7, 2)"),
    ("CHISQ.DIST", "CHISQ.DIST(2, 2, TRUE)"),
    ("CHISQ.DIST.RT", "CHISQ.DIST.RT(2, 5)"),
    ("CHISQ.INV", "CHISQ.INV(0.93, 1)"),
    ("CHISQ.INV.RT", "CHISQ.INV.RT(0.07, 1)"),
    ("CLOSINGBALANCEMONTH", "CLOSINGBALANCEMONTH([Q], Cal[Date])"),
    ("CLOSINGBALANCEQUARTER", "CLOSINGBALANCEQUARTER([Q], Cal[Date])"),
    ("CLOSINGBALANCEWEEK", "CLOSINGBALANCEWEEK([Q], Greg)"),
    ("CLOSINGBALANCEYEAR", "CLOSINGBALANCEYEAR([Q], Cal[Date])"),
    ("COALESCE", "COALESCE(BLANK(), 1)"),
    ("COLLAPSE", "@COLLAPSE([S], ROWS)"),
    ("COLLAPSEALL", "@COLLAPSEALL([S], ROWS)"),
    ("COLUMNSTATISTICS", "EVALUATE COLUMNSTATISTICS()"),
    ("COMBIN", "COMBIN(7, 2)"),
    ("COMBINA", "COMBINA(7, 2)"),
    ("COMBINEVALUES", r#"COMBINEVALUES(",", 1, 2)"#),
    ("CONCATENATE", r#"CONCATENATE("a", "b")"#),
    ("CONCATENATEX", r#"CONCATENATEX(Emp, Emp[Name], ",")"#),
    ("CONFIDENCE.NORM", "CONFIDENCE.NORM(0.05, 2.5, 50)"),
    ("CONFIDENCE.T", "CONFIDENCE.T(0.05, 1, 50)"),
    ("CONTAINS", "CONTAINS(Emp, Emp[Id], 1)"),
    ("CONTAINSROW", "CONTAINSROW({1, 2}, 1)"),
    ("CONTAINSSTRING", r#"CONTAINSSTRING("abc", "b")"#),
    ("CONTAINSSTRINGEXACT", r#"CONTAINSSTRINGEXACT("abc", "b")"#),
    ("CONVERT", "CONVERT(1, STRING)"),
    ("COS", "COS(0.5)"),
    ("COSH", "COSH(0.5)"),
    ("COT", "COT(0.5)"),
    ("COTH", "COTH(0.5)"),
    ("COUNT", "COUNT(Stock[Qty])"),
    ("COUNTA", "COUNTA(Stock[Qty])"),
    ("COUNTAX", "COUNTAX(Stock, Stock[Qty])"),
    ("COUNTBLANK", "COUNTBLANK(Stock[Qty])"),
    ("COUNTROWS", "COUNTROWS(Stock)"),
    ("COUNTX", "COUNTX(Stock, Stock[Qty])"),
    ("COUPDAYBS", "COUPDAYBS(DATE(2011, 1, 25), DATE(2011, 11, 15), 2, 1)"),
    ("COUPDAYS", "COUPDAYS(DATE(2011, 1, 25), DATE(2011, 11, 15), 2, 1)"),
    ("COUPDAYSNC", "COUPDAYSNC(DATE(2011, 1, 25), DATE(2011, 11, 15), 2, 1)"),
    ("COUPNCD", "COUPNCD(DATE(2011, 1, 25), DATE(2011, 11, 15), 2, 1)"),
    ("COUPNUM", "COUPNUM(DATE(2007, 1, 25), DATE(2008, 11, 15), 2, 1)"),
    ("COUPPCD", "COUPPCD(DATE(2011, 1, 25), DATE(2011, 11, 15), 2, 1)"),
    ("CROSSFILTER", "CALCULATE([Q], CROSSFILTER(Stock[Day], Cal[Date], BOTH))"),
    ("CROSSJOIN", "EVALUATE CROSSJOIN(Emp, {1})"),
    ("CUMIPMT", "CUMIPMT(0.09 / 12, 30 * 12, 125000, 13, 24, 1)"),
    ("CUMPRINC", "CUMPRINC(0.09 / 12, 30 * 12, 125000, 13, 24, 1)"),
    ("CURRENCY", "CURRENCY(1)"),
    ("CURRENTGROUP", r#"EVALUATE GROUPBY(Emp, Emp[Boss], "x", SUMX(CURRENTGROUP(), Emp[Id]))"#),
    ("CUSTOMDATA", "CUSTOMDATA()"),
    ("DATATABLE", r#"EVALUATE DATATABLE("a", INTEGER, {{1}})"#),
    ("DATE", "DATE(2024, 5, 3)"),
    ("DATEADD", "COUNTROWS(DATEADD(Cal[Date], -1, YEAR))"),
    ("DATEDIFF", "DATEDIFF(DATE(2024, 5, 3), DATE(2024, 5, 3), DAY)"),
    ("DATESBETWEEN", "COUNTROWS(DATESBETWEEN(Cal[Date], DATE(2024, 5, 3), DATE(2024, 5, 3)))"),
    ("DATESINPERIOD", "COUNTROWS(DATESINPERIOD(Cal[Date], DATE(2024, 5, 3), -1, MONTH))"),
    ("DATESMTD", "COUNTROWS(DATESMTD(Cal[Date]))"),
    ("DATESQTD", "COUNTROWS(DATESQTD(Cal[Date]))"),
    ("DATESWTD", "COUNTROWS(DATESWTD(Greg))"),
    ("DATESYTD", "COUNTROWS(DATESYTD(Cal[Date]))"),
    ("DATEVALUE", r#"DATEVALUE("2024-05-03")"#),
    ("DAY", "DAY(DATE(2024, 5, 3))"),
    ("DB", "DB(1000000, 0, 6, 1, 2)"),
    ("DDB", "DDB(1000000, 0, 10, 5, 1.5)"),
    ("DEGREES", "DEGREES(0.5)"),
    ("DETAILROWS", "EVALUATE DETAILROWS([Q])"),
    ("DISC", "DISC(DATE(2018, 7, 1), DATE(2048, 1, 1), 97.975, 100, 1)"),
    ("DISTINCT", "EVALUATE DISTINCT(Emp[Boss])"),
    ("DISTINCTCOUNT", "DISTINCTCOUNT(Stock[Qty])"),
    ("DISTINCTCOUNTNOBLANK", "DISTINCTCOUNTNOBLANK(Stock[Qty])"),
    ("DIVIDE", "DIVIDE(7, 2)"),
    ("DOLLARDE", "DOLLARDE(1.02, 16)"),
    ("DOLLARFR", "DOLLARFR(1.125, 16)"),
    ("DURATION", "DURATION(DATE(2018, 7, 1), DATE(2048, 1, 1), 0.08, 0.09, 2, 1)"),
    ("EARLIER", "SUMX(Emp, COUNTROWS(FILTER(Emp, Emp[Id] <= EARLIER(Emp[Id]))))"),
    ("EARLIEST", "SUMX(Emp, COUNTROWS(FILTER(Emp, Emp[Id] <= EARLIEST(Emp[Id]))))"),
    ("EDATE", "EDATE(DATE(2024, 5, 3), 1)"),
    ("EFFECT", "EFFECT(0.0525, 4)"),
    ("ENDOFMONTH", "COUNTROWS(ENDOFMONTH(Cal[Date]))"),
    ("ENDOFQUARTER", "COUNTROWS(ENDOFQUARTER(Cal[Date]))"),
    ("ENDOFWEEK", "COUNTROWS(ENDOFWEEK(Greg))"),
    ("ENDOFYEAR", "COUNTROWS(ENDOFYEAR(Cal[Date]))"),
    ("EOMONTH", "EOMONTH(DATE(2024, 5, 3), 1)"),
    ("ERROR", r#"IFERROR(ERROR("a"), 1)"#),
    ("EVALUATEANDLOG", r#"EVALUATEANDLOG([Q], "a")"#),
    ("EVEN", "EVEN(0.5)"),
    ("EXACT", r#"EXACT("a", "A")"#),
    ("EXCEPT", "EVALUATE EXCEPT({1, 2}, {1})"),
    ("EXP", "EXP(0.5)"),
    ("EXPAND", "@EXPAND(SUM([S]), ROWS)"),
    ("EXPANDALL", "@EXPANDALL(SUM([S]), ROWS)"),
    ("EXPON.DIST", "EXPON.DIST(0.2, 10, TRUE)"),
    ("EXTERNALMEASURE", r#"EXTERNALMEASURE("Q", INTEGER, "Remote")"#),
    ("FACT", "FACT(0.5)"),
    ("FALSE", "FALSE()"),
    ("FILTER", "COUNTROWS(FILTER(Stock, Stock[Qty] = 1))"),
    ("FILTERS", "EVALUATE FILTERS(Emp[Boss])"),
    ("FIND", r#"FIND("b", "abc")"#),
    ("FIRST", "@FIRST([S])"),
    ("FIRSTDATE", "COUNTROWS(FIRSTDATE(Cal[Date]))"),
    ("FIRSTNONBLANK", "EVALUATE FIRSTNONBLANK(Emp[Boss], 1)"),
    ("FIRSTNONBLANKVALUE", "FIRSTNONBLANKVALUE(Emp[Boss], COUNTROWS(Emp))"),
    ("FIXED", "FIXED(1.5, 1)"),
    ("FLOOR", "FLOOR(7, 2)"),
    ("FORMAT", r#"FORMAT(1.5, "0.00")"#),
    ("FV", "FV(0.06 / 12, 10, -200, -500, 1)"),
    ("GCD", "GCD(7, 2)"),
    ("GENERATE", "EVALUATE GENERATE(Emp, {1})"),
    ("GENERATEALL", "EVALUATE GENERATEALL(Emp, {1})"),
    ("GENERATESERIES", "EVALUATE GENERATESERIES(1, 3)"),
    ("GEOMEAN", "GEOMEAN(Stock[Qty])"),
    ("GEOMEANX", "GEOMEANX(Stock, Stock[Qty])"),
    ("GROUPBY", "EVALUATE GROUPBY(Emp, Emp[Boss])"),
    ("HASONEFILTER", "HASONEFILTER(Emp[Boss])"),
    ("HASONEVALUE", "HASONEVALUE(Emp[Boss])"),
    ("HOUR", "HOUR(DATE(2024, 5, 3))"),
    ("IF", "IF(1 = 1, 1, 2)"),
    ("IF.EAGER", "IF.EAGER(1 = 1, 1, 2)"),
    ("IFERROR", "IFERROR(1, 2)"),
    ("IGNORE", r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "x", IGNORE([Q]))"#),
    ("INDEX", "EVALUATE INDEX(1, ALL(Emp), ORDERBY(Emp[Id]))"),
    ("INT", "INT(0.5)"),
    ("INTERSECT", "EVALUATE INTERSECT({1, 2}, {1})"),
    ("INTRATE", "INTRATE(DATE(2008, 2, 15), DATE(2008, 5, 15), 1000000, 1014420, 2)"),
    ("IPMT", "IPMT(0.1 / 12, 1, 3 * 12, 8000)"),
    ("ISAFTER", "ISAFTER(2, 1, ASC)"),
    ("ISATLEVEL", "@IF(ISATLEVEL([Quarter]), 1, 0)"),
    ("ISBLANK", "ISBLANK(1)"),
    ("ISBOOLEAN", "ISBOOLEAN(1)"),
    ("ISCROSSFILTERED", "ISCROSSFILTERED(Emp[Boss])"),
    ("ISCURRENCY", "ISCURRENCY(1)"),
    ("ISDATETIME", "ISDATETIME(1)"),
    ("ISDECIMAL", "ISDECIMAL(1)"),
    ("ISDOUBLE", "ISDOUBLE(1)"),
    ("ISEMPTY", "ISEMPTY(Emp)"),
    ("ISERROR", "ISERROR(1)"),
    ("ISEVEN", "ISEVEN(0.5)"),
    ("ISFILTERED", "ISFILTERED(Emp[Boss])"),
    ("ISINSCOPE", "ISINSCOPE(Emp[Boss])"),
    ("ISINT64", "ISINT64(1)"),
    ("ISINTEGER", "ISINTEGER(1)"),
    ("ISLOGICAL", "ISLOGICAL(1)"),
    ("ISNONTEXT", "ISNONTEXT(1)"),
    ("ISNUMBER", "ISNUMBER(1)"),
    ("ISNUMERIC", "ISNUMERIC(1)"),
    ("ISO.CEILING", "ISO.CEILING(0.5)"),
    ("ISODD", "ISODD(0.5)"),
    ("ISONORAFTER", "ISONORAFTER(2, 1, ASC)"),
    ("ISPMT", "ISPMT(0.1, 1, 4, 4000)"),
    ("ISSELECTEDMEASURE", r#"CALCULATE([Q], Calc[Item] = "is")"#),
    ("ISSTRING", "ISSTRING(1)"),
    ("ISSUBTOTAL", r#"EVALUATE SUMMARIZE(Cal, ROLLUP(Cal[Year]), "x", ISSUBTOTAL(Cal[Year]))"#),
    ("ISTEXT", "ISTEXT(1)"),
    ("KEEPFILTERS", "CALCULATE([Q], KEEPFILTERS(Cal[Year] = 2024))"),
    ("LAST", "@LAST([S])"),
    ("LASTDATE", "COUNTROWS(LASTDATE(Cal[Date]))"),
    ("LASTNONBLANK", "EVALUATE LASTNONBLANK(Emp[Boss], 1)"),
    ("LASTNONBLANKVALUE", "LASTNONBLANKVALUE(Emp[Boss], COUNTROWS(Emp))"),
    ("LCM", "LCM(7, 2)"),
    ("LEFT", r#"LEFT("abc", 1)"#),
    ("LEN", r#"LEN("a b")"#),
    ("LINEST", "EVALUATE LINEST(Emp[Pay], Emp[Id])"),
    ("LINESTX", "EVALUATE LINESTX(Emp, Emp[Pay], Emp[Id])"),
    ("LN", "LN(0.5)"),
    ("LOG", "LOG(0.5)"),
    ("LOG10", "LOG10(0.5)"),
    ("LOOKUP", r#"@LOOKUP([S], [Quarter], "2024-Q1")"#),
    ("LOOKUPVALUE", "LOOKUPVALUE(Emp[Name], Emp[Id], 1)"),
    ("LOOKUPWITHTOTALS", r#"@LOOKUPWITHTOTALS([S], [Quarter], "2024-Q1")"#),
    ("LOWER", r#"LOWER("a b")"#),
    ("MATCHBY", "SUMX(Emp, ROWNUMBER(ALL(Emp), ORDERBY(Emp[Id]), MATCHBY(Emp[Id])))"),
    ("MAX", "MAX(Stock[Qty])"),
    ("MAXA", "MAXA(Stock[Qty])"),
    ("MAXX", "MAXX(Stock, Stock[Qty])"),
    ("MDURATION", "MDURATION(DATE(2008, 1, 1), DATE(2016, 1, 1), 0.08, 0.09, 2, 1)"),
    ("MEDIAN", "MEDIAN(Stock[Qty])"),
    ("MEDIANX", "MEDIANX(Stock, Stock[Qty])"),
    ("MID", r#"MID("abc", 2, 1)"#),
    ("MIN", "MIN(Stock[Qty])"),
    ("MINA", "MINA(Stock[Qty])"),
    ("MINUTE", "MINUTE(DATE(2024, 5, 3))"),
    ("MINX", "MINX(Stock, Stock[Qty])"),
    ("MOD", "MOD(7, 2)"),
    ("MONTH", "MONTH(DATE(2024, 5, 3))"),
    ("MOVINGAVERAGE", "@MOVINGAVERAGE([S], 2)"),
    ("MROUND", "MROUND(7, 2)"),
    ("NAMEOF", "NAMEOF(Emp[Id])"),
    ("NATURALINNERJOIN", "EVALUATE NATURALINNERJOIN(Stock, Cal)"),
    ("NATURALJOINUSAGE", "NATURALJOINUSAGE(Emp)"),
    ("NATURALLEFTOUTERJOIN", "EVALUATE NATURALLEFTOUTERJOIN(Stock, Cal)"),
    ("NETWORKDAYS", "NETWORKDAYS(DATE(2024, 5, 3), DATE(2024, 5, 3))"),
    ("NEXT", "@NEXT([S])"),
    ("NEXTDAY", "COUNTROWS(NEXTDAY(Cal[Date]))"),
    ("NEXTMONTH", "COUNTROWS(NEXTMONTH(Cal[Date]))"),
    ("NEXTQUARTER", "COUNTROWS(NEXTQUARTER(Cal[Date]))"),
    ("NEXTWEEK", "COUNTROWS(NEXTWEEK(Greg))"),
    ("NEXTYEAR", "COUNTROWS(NEXTYEAR(Cal[Date]))"),
    ("NOMINAL", "NOMINAL(0.053543, 4)"),
    ("NONVISUAL", r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], NONVISUAL(TREATAS({2024}, Cal[Year])), "x", [Q])"#),
    ("NORM.DIST", "NORM.DIST(42, 40, 1.5, TRUE)"),
    ("NORM.INV", "NORM.INV(0.908789, 40, 1.5)"),
    ("NORM.S.DIST", "NORM.S.DIST(1.333333, TRUE)"),
    ("NORM.S.INV", "NORM.S.INV(0.908789)"),
    ("NOT", "IF(NOT(ISBLANK(1)), 1, 2)"),
    ("NOW", "NOW()"),
    ("NPER", "NPER(0.12 / 12, -100, -1000, 10000, 1)"),
    ("ODD", "ODD(0.5)"),
    ("ODDFPRICE", "ODDFPRICE(DATE(2008, 11, 11), DATE(2021, 3, 1), DATE(2008, 10, 15), DATE(2009, 3, 1), 0.0785, 0.0625, 100, 2, 1)"),
    ("ODDFYIELD", "ODDFYIELD(DATE(2008, 11, 11), DATE(2021, 3, 1), DATE(2008, 10, 15), DATE(2009, 3, 1), 0.0575, 84.5, 100, 2, 0)"),
    ("ODDLPRICE", "ODDLPRICE(DATE(2008, 2, 7), DATE(2008, 6, 15), DATE(2007, 10, 15), 0.0375, 0.0405, 100, 2, 0)"),
    ("ODDLYIELD", "ODDLYIELD(DATE(2008, 4, 20), DATE(2008, 6, 15), DATE(2007, 12, 24), 0.0375, 99.875, 100, 2, 0)"),
    ("OFFSET", "SUMX(Emp, COUNTROWS(OFFSET(-1, ALL(Emp), ORDERBY(Emp[Id]))))"),
    ("OPENINGBALANCEMONTH", "OPENINGBALANCEMONTH([Q], Cal[Date])"),
    ("OPENINGBALANCEQUARTER", "OPENINGBALANCEQUARTER([Q], Cal[Date])"),
    ("OPENINGBALANCEWEEK", "OPENINGBALANCEWEEK([Q], Greg)"),
    ("OPENINGBALANCEYEAR", "OPENINGBALANCEYEAR([Q], Cal[Date])"),
    ("OR", "OR(TRUE, FALSE)"),
    ("ORDERBY", "SUMX(Emp, ROWNUMBER(ALL(Emp), ORDERBY(Emp[Id], DESC)))"),
    ("PARALLELPERIOD", "COUNTROWS(PARALLELPERIOD(Cal[Date], -1, YEAR))"),
    ("PARTITIONBY", "SUMX(Emp, ROWNUMBER(ALL(Emp), ORDERBY(Emp[Id]), PARTITIONBY(Emp[Boss])))"),
    ("PATH", r#"CONCATENATEX(Emp, PATH(Emp[Id], Emp[Boss]), ",")"#),
    ("PATHCONTAINS", r#"PATHCONTAINS("1|2", 1)"#),
    ("PATHITEM", r#"PATHITEM("1|2", 1)"#),
    ("PATHITEMREVERSE", r#"PATHITEMREVERSE("1|2", 1)"#),
    ("PATHLENGTH", r#"PATHLENGTH("1|2")"#),
    ("PDURATION", "PDURATION(0.025, 2000, 2200)"),
    ("PERCENTILE.EXC", "PERCENTILE.EXC(Stock[Qty], 0.5)"),
    ("PERCENTILE.INC", "PERCENTILE.INC(Stock[Qty], 0.5)"),
    ("PERCENTILEX.EXC", "PERCENTILEX.EXC(Stock, Stock[Qty], 0.5)"),
    ("PERCENTILEX.INC", "PERCENTILEX.INC(Stock, Stock[Qty], 0.5)"),
    ("PERMUT", "PERMUT(7, 2)"),
    ("PI", "PI()"),
    ("PMT", "PMT(0.08 / 12, 10, 10000, 0, 1)"),
    ("POISSON.DIST", "POISSON.DIST(2, 5, TRUE)"),
    ("POWER", "POWER(7, 2)"),
    ("PPMT", "PPMT(0.1 / 12, 1, 2 * 12, 2000)"),
    ("PREVIOUS", "@PREVIOUS([S])"),
    ("PREVIOUSDAY", "COUNTROWS(PREVIOUSDAY(Cal[Date]))"),
    ("PREVIOUSMONTH", "COUNTROWS(PREVIOUSMONTH(Cal[Date]))"),
    ("PREVIOUSQUARTER", "COUNTROWS(PREVIOUSQUARTER(Cal[Date]))"),
    ("PREVIOUSWEEK", "COUNTROWS(PREVIOUSWEEK(Greg))"),
    ("PREVIOUSYEAR", "COUNTROWS(PREVIOUSYEAR(Cal[Date]))"),
    ("PRICE", "PRICE(DATE(2008, 2, 15), DATE(2017, 11, 15), 0.0575, 0.065, 100, 2, 0)"),
    ("PRICEDISC", "PRICEDISC(DATE(2008, 2, 16), DATE(2008, 3, 1), 0.0525, 100, 2)"),
    ("PRICEMAT", "PRICEMAT(DATE(2008, 2, 15), DATE(2008, 4, 13), DATE(2007, 11, 11), 0.061, 0.061, 0)"),
    ("PRODUCT", "PRODUCT(Stock[Qty])"),
    ("PRODUCTX", "PRODUCTX(Stock, Stock[Qty])"),
    ("PV", "PV(0.08 / 12, 12 * 20, 500, 0, 0)"),
    ("QUARTER", "QUARTER(DATE(2024, 5, 3))"),
    ("QUOTIENT", "QUOTIENT(7, 2)"),
    ("RADIANS", "RADIANS(0.5)"),
    ("RAND", "RAND()"),
    ("RANDBETWEEN", "RANDBETWEEN(1, 10)"),
    ("RANGE", "@SUMX(RANGE(-1), [S])"),
    ("RANK", "SUMX(Emp, RANK(DENSE, ALL(Emp), ORDERBY(Emp[Id])))"),
    ("RANK.EQ", "RANK.EQ(1, Emp[Id])"),
    ("RANKX", "SUMX(Emp, RANKX(ALL(Emp), Emp[Id]))"),
    ("RATE", "RATE(4 * 12, -200, 8000)"),
    ("RECEIVED", "RECEIVED(DATE(2008, 2, 15), DATE(2008, 5, 15), 1000000, 0.0575, 2)"),
    ("RELATED", "SUMX(Stock, RELATED(Cal[Year]))"),
    ("RELATEDTABLE", "SUMX(Cal, COUNTROWS(RELATEDTABLE(Stock)))"),
    ("REMOVEFILTERS", "CALCULATE([Q], REMOVEFILTERS(Cal))"),
    ("REPLACE", r#"REPLACE("abc", 1, 1, "z")"#),
    ("REPT", r#"REPT("a", 2)"#),
    ("RIGHT", r#"RIGHT("abc", 1)"#),
    ("ROLLUP", r#"EVALUATE SUMMARIZE(Cal, ROLLUP(Cal[Year]), "x", 1)"#),
    ("ROLLUPADDISSUBTOTAL", r#"EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Cal[Year], "t"), "x", [Q])"#),
    ("ROLLUPGROUP", r#"EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(ROLLUPGROUP(Cal[Year], Cal[Quarter]), "t"), "x", [Q])"#),
    ("ROLLUPISSUBTOTAL", r#"EVALUATE ADDMISSINGITEMS(Cal[Year], SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Cal[Year], "t"), "x", [Q]), ROLLUPISSUBTOTAL(Cal[Year], [t]))"#),
    ("ROUND", "ROUND(7, 2)"),
    ("ROUNDDOWN", "ROUNDDOWN(7, 2)"),
    ("ROUNDUP", "ROUNDUP(7, 2)"),
    ("ROW", r#"EVALUATE ROW("x", 1)"#),
    ("ROWNUMBER", "SUMX(Emp, ROWNUMBER(ALL(Emp), ORDERBY(Emp[Id])))"),
    ("RRI", "RRI(4 * 12, 10000, 21000)"),
    ("RUNNINGSUM", "@RUNNINGSUM([S])"),
    ("SAMEPERIODLASTYEAR", "COUNTROWS(SAMEPERIODLASTYEAR(Cal[Date]))"),
    ("SAMPLE", "EVALUATE SAMPLE(1, Emp, Emp[Id])"),
    ("SAMPLEAXISWITHLOCALMINMAX", r#"EVALUATE SAMPLEAXISWITHLOCALMINMAX(100, SUMMARIZECOLUMNS(Cal[Year], "x", [Q]), Cal[Year], [x], 10)"#),
    ("SAMPLECARTESIANPOINTSBYCOVER", "EVALUATE SAMPLECARTESIANPOINTSBYCOVER(2, Emp, Emp[Id], Emp[Pay])"),
    ("SEARCH", r#"SEARCH("b", "abc")"#),
    ("SECOND", "SECOND(DATE(2024, 5, 3))"),
    ("SELECTCOLUMNS", r#"EVALUATE SELECTCOLUMNS(Emp, "x", 1)"#),
    ("SELECTEDMEASURE", r#"CALCULATE([Q], Calc[Item] = "twice")"#),
    ("SELECTEDMEASUREFORMATSTRING", r#"CALCULATE([Q], Calc[Item] = "format")"#),
    ("SELECTEDMEASURENAME", r#"CALCULATE([Q], Calc[Item] = "name")"#),
    ("SELECTEDVALUE", "SELECTEDVALUE(Emp[Boss])"),
    ("SIGN", "SIGN(0.5)"),
    ("SIN", "SIN(0.5)"),
    ("SINH", "SINH(0.5)"),
    ("SLN", "SLN(30000, 7500, 10)"),
    ("SQRT", "SQRT(0.5)"),
    ("SQRTPI", "SQRTPI(0.5)"),
    ("STARTOFMONTH", "COUNTROWS(STARTOFMONTH(Cal[Date]))"),
    ("STARTOFQUARTER", "COUNTROWS(STARTOFQUARTER(Cal[Date]))"),
    ("STARTOFWEEK", "COUNTROWS(STARTOFWEEK(Greg))"),
    ("STARTOFYEAR", "COUNTROWS(STARTOFYEAR(Cal[Date]))"),
    ("STDEV.P", "STDEV.P(Stock[Qty])"),
    ("STDEV.S", "STDEV.S(Stock[Qty])"),
    ("STDEVX.P", "STDEVX.P(Stock, Stock[Qty])"),
    ("STDEVX.S", "STDEVX.S(Stock, Stock[Qty])"),
    ("SUBSTITUTE", r#"SUBSTITUTE("abc", "b", "z")"#),
    ("SUBSTITUTEWITHINDEX", r#"EVALUATE SUBSTITUTEWITHINDEX(Emp, "i", VALUES(Emp[Boss]), Emp[Boss])"#),
    ("SUM", "SUM(Stock[Qty])"),
    ("SUMMARIZE", "EVALUATE SUMMARIZE(Cal, Cal[Year])"),
    ("SUMMARIZECOLUMNS", r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "x", [Q])"#),
    ("SUMX", "SUMX(Stock, Stock[Qty])"),
    ("SWITCH", "SWITCH(1, 1, 2, 3)"),
    ("SYD", "SYD(30000, 7500, 10, 1)"),
    ("T.DIST", "T.DIST(60, 1, TRUE)"),
    ("T.DIST.2T", "T.DIST.2T(1.959999998, 60)"),
    ("T.DIST.RT", "T.DIST.RT(1.959999998, 60)"),
    ("T.INV", "T.INV(0.75, 2)"),
    ("T.INV.2T", "T.INV.2T(0.546449, 60)"),
    ("TABLEOF", "COUNTROWS(TABLEOF(Emp[Id]))"),
    ("TAN", "TAN(0.5)"),
    ("TANH", "TANH(0.5)"),
    ("TBILLEQ", "TBILLEQ(DATE(2008, 3, 31), DATE(2008, 6, 1), 0.0914)"),
    ("TBILLPRICE", "TBILLPRICE(DATE(2008, 3, 31), DATE(2008, 6, 1), 0.09)"),
    ("TBILLYIELD", "TBILLYIELD(DATE(2008, 3, 31), DATE(2008, 6, 1), 98.45)"),
    ("TEXTCONTAINS", r#"COUNTROWS(FILTER(Emp, TEXTCONTAINS(Emp[Name], "Ann")))"#),
    ("TEXTSIMILARITY", r#"SUMX(Emp, TEXTSIMILARITY(Emp[Name], "Ann"))"#),
    ("TIME", "TIME(1, 2, 3)"),
    ("TIMEVALUE", r#"TIMEVALUE("01:02:03")"#),
    ("TOCSV", "TOCSV(VALUES(Emp[Id]))"),
    ("TODAY", "TODAY()"),
    ("TOJSON", "TOJSON(VALUES(Emp[Name]))"),
    ("TOPN", "EVALUATE TOPN(1, Emp, Emp[Id])"),
    ("TOPNSKIP", "EVALUATE TOPNSKIP(1, 1, Emp, Emp[Id])"),
    ("TOTALMTD", "TOTALMTD([Q], Cal[Date])"),
    ("TOTALQTD", "TOTALQTD([Q], Cal[Date])"),
    ("TOTALWTD", "TOTALWTD([Q], Greg)"),
    ("TOTALYTD", "TOTALYTD([Q], Cal[Date])"),
    ("TREATAS", "EVALUATE TREATAS({2024}, Cal[Year])"),
    ("TRIM", r#"TRIM("a b")"#),
    ("TRUE", "TRUE()"),
    ("TRUNC", "TRUNC(1.5)"),
    ("UNICHAR", "UNICHAR(65)"),
    ("UNICODE", r#"UNICODE("a b")"#),
    ("UNION", "EVALUATE UNION({1}, {2})"),
    ("UPPER", r#"UPPER("a b")"#),
    ("USERCULTURE", "USERCULTURE()"),
    ("USERELATIONSHIP", "CALCULATE([Q], USERELATIONSHIP(Stock[Day], Cal[Date]))"),
    ("USERNAME", "USERNAME()"),
    ("USEROBJECTID", "USEROBJECTID()"),
    ("USERPRINCIPALNAME", "USERPRINCIPALNAME()"),
    ("UTCNOW", "UTCNOW()"),
    ("UTCTODAY", "UTCTODAY()"),
    ("VALUE", r#"VALUE("1")"#),
    ("VALUES", "EVALUATE VALUES(Emp[Boss])"),
    ("VAR.P", "VAR.P(Stock[Qty])"),
    ("VAR.S", "VAR.S(Stock[Qty])"),
    ("VARX.P", "VARX.P(Stock, Stock[Qty])"),
    ("VARX.S", "VARX.S(Stock, Stock[Qty])"),
    ("VDB", "VDB(2400, 300, 10 * 12, 6, 18, 3)"),
    ("WEEKDAY", "WEEKDAY(DATE(2024, 5, 3))"),
    ("WEEKNUM", "WEEKNUM(DATE(2024, 5, 3))"),
    ("WINDOW", "EVALUATE WINDOW(1, ABS, 2, ABS, ALL(Emp), ORDERBY(Emp[Id]))"),
    ("XIRR", "XIRR(Flow, Flow[Paid], Flow[On])"),
    ("XNPV", "XNPV(Flow, Flow[Paid], Flow[On], 0.09)"),
    ("YEAR", "YEAR(DATE(2024, 5, 3))"),
    ("YEARFRAC", "YEARFRAC(DATE(2024, 5, 3), DATE(2024, 5, 3))"),
    ("YIELD", "YIELD(DATE(2008, 2, 15), DATE(2016, 11, 15), 0.0575, 95.04287, 100, 2, 0)"),
    ("YIELDDISC", "YIELDDISC(DATE(2008, 2, 16), DATE(2008, 3, 1), 99.795, 100, 2)"),
    ("YIELDMAT", "YIELDMAT(DATE(2008, 3, 15), DATE(2008, 11, 3), DATE(2007, 11, 8), 0.0625, 100.0123, 0)"),
];

/// `Cal`, `Stock` and `Biz` of the calendar corpus, employees and their bosses, cash flows, and a
/// calculation group.
fn session() -> Session {
    let mut m: Value =
        serde_json::from_str(include_str!("../tests/dax_leftovers/calendar.bim")).expect("the model");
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
    let tables = m["model"]["tables"].as_array_mut().expect("tables");
    // (CALENDARAUTO reads the dates of tables that are not calculated)
    tables.push(
        json!({"name": "Raw", "columns": [{"name": "Day", "dataType": "dateTime", "sourceColumn": "Day"}],
        "partitions": [{"name": "Raw", "source": {"type": "m",
            "expression": "#table(type table [Day = date], {{#date(2024, 5, 3)}})"}}]}),
    );
    tables.push(table(
        "Emp",
        &[
            ("Id", "int64"),
            ("Boss", "int64"),
            ("Name", "string"),
            ("Pay", "double"),
        ],
        "DATATABLE(\"Id\", INTEGER, \"Boss\", INTEGER, \"Name\", STRING, \"Pay\", DOUBLE, \
         {{1, BLANK(), \"Ann\", 9.5}, {2, 1, \"Bob\", 7}, {3, 1, \"Cid\", 6.5}, {4, 3, \"Dee\", 4}})",
    ));
    tables.push(table(
        "Flow",
        &[("On", "dateTime"), ("Paid", "double")],
        "DATATABLE(\"On\", DATETIME, \"Paid\", DOUBLE, {{\"2014-01-01\", -10000}, {\"2014-03-01\", 2750}, \
         {\"2014-10-30\", 4250}, {\"2015-02-15\", 3250}, {\"2015-04-01\", 2750}})",
    ));
    tables.push(json!({"name": "Calc",
        "calculationGroup": {"precedence": 1, "calculationItems": [
            {"name": "twice", "expression": "2 * SELECTEDMEASURE()"},
            {"name": "name", "expression": "SELECTEDMEASURENAME()"},
            {"name": "is", "expression": "IF(ISSELECTEDMEASURE([Q]), 1, 0)"},
            {"name": "format", "expression": "SELECTEDMEASUREFORMATSTRING()"}]},
        "columns": [{"name": "Item", "dataType": "string", "sourceColumn": "Name"}],
        "partitions": [{"name": "Calc", "source": {"type": "calculationGroup"}}]}));
    let mut s = Session::new();
    s.model = Some(bicraft_tmsl::read(&m.to_string()).expect("the model"));
    s
}

/// How BIcraft words that its evaluator does not do something, as against an error of the query.
const REFUSAL: &str = "not supported by bicraft's DAX evaluator";

/// How the validation words a call the engine refuses too, before any evaluation.
const INVALID: &str = "the query is not valid";

fn query_of(name: &str, call: &str) -> String {
    match call.strip_prefix('@') {
        Some(e) => format!("{SHAPE}{e} EVALUATE 'V'"),
        None if name.starts_with("INFO.") => format!("EVALUATE {name}()"),
        None if call.starts_with("EVALUATE ") => call.to_string(),
        None => format!("EVALUATE ROW(\"x\", {call})"),
    }
}

fn calls() -> BTreeMap<&'static str, &'static str> {
    let mut m: BTreeMap<&str, &str> = BTreeMap::new();
    for (n, c) in CALLS {
        assert!(m.insert(n, c).is_none(), "{n} has two calls");
    }
    for sig in bicraft_dax::all_functions() {
        if sig.name.starts_with("INFO.") {
            m.insert(sig.name, "");
        }
        assert!(m.contains_key(sig.name), "{}: no call of it here", sig.name);
    }
    m
}

#[test]
fn every_catalogued_function_is_evaluated_or_listed_as_refused() {
    let mut s = session();
    let mut refused: Vec<(&str, String)> = Vec::new();
    let mut failed = Vec::new();
    let calls = calls();
    for (name, call) in &calls {
        let q = query_of(name, call);
        match super::storage_tests::evaluate(&mut s, &q, true) {
            Ok(_) => {}
            // the reader's name: there is one under View as
            Err(e) if e.contains("no signed-in user") => {
                let view = |p| json!({"action": "view_as", "roles": [], "user": p});
                s.execute("view.interact", &view("ann@contoso.test"))
                    .expect("a user");
                let told = super::storage_tests::evaluate(&mut s, &q, true).expect("the user's name");
                assert!(told.to_string().contains("ann@contoso.test"), "{name}: {told}");
                s.execute("view.interact", &json!({"action": "view_as", "roles": []}))
                    .expect("no user");
            }
            Err(e) if e.contains(REFUSAL) => refused.push((name, e)),
            Err(e) if e.contains(INVALID) && REFUSED.iter().any(|(n, _)| n == name) => {
                refused.push((name, e));
            }
            Err(e) => failed.push(format!("{name}: {q}: {e}")),
        }
    }
    assert!(failed.is_empty(), "calls that fail:\n{}", failed.join("\n"));
    println!(
        "{} of {} functions evaluated, {} refused: {}",
        calls.len() - refused.len(),
        calls.len(),
        refused.len(),
        refused.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(" ")
    );
    let expected: Vec<&str> = REFUSED.iter().map(|(n, _)| *n).collect();
    let told: Vec<String> = refused
        .iter()
        .filter(|(n, _)| !expected.contains(n))
        .map(|(n, e)| format!("{n}: {e}"))
        .collect();
    assert!(
        told.is_empty(),
        "{} refused and not listed:\n{}",
        told.len(),
        told.join("\n")
    );
    let evaluated: Vec<&&str> = expected
        .iter()
        .filter(|n| !refused.iter().any(|(r, _)| r == *n))
        .collect();
    assert!(
        evaluated.is_empty(),
        "listed as refused, and evaluated: {evaluated:?}"
    );
}

#[test]
fn the_row_by_row_evaluator_has_no_function_of_its_own() {
    let s = session();
    let model = s.model.as_ref().expect("a model");
    let mut own = Vec::new();
    for (name, call) in calls() {
        if call.is_empty() || call.starts_with('@') || call.starts_with("EVALUATE ") {
            continue;
        }
        // (some are read as conditions only)
        let compiles = |call: &str| {
            let (Some(e), _) = bicraft_dax::parse_expression(call) else {
                panic!("{name}: {call} does not parse");
            };
            let mut c = Compiler {
                model,
                leaves: Vec::new(),
                keep: Vec::new(),
                keep_table: None,
                row: None,
                blocked: Vec::new(),
            };
            c.expr(&e, "Stock", &RowEnv::new(), 0).is_ok()
        };
        if compiles(call) || compiles(&format!("IF({call}, 1, 2)")) {
            own.push(name);
        }
    }
    assert_eq!(own, ROW_BY_ROW);
    for n in own {
        assert!(
            !REFUSED.iter().any(|(r, _)| *r == n),
            "{n}: the general evaluator refuses it"
        );
    }
}

/// The probes of the signature corpus where BIcraft and the engine disagree on whether there is a value,
/// and why; the engine gave one in all of them but the last three.
const APART: &[(&str, &str)] = &[
    ("AVERAGEA/0-measure", "a measure in place of a column"),
    (
        "CLOSINGBALANCEYEAR/3-table",
        "a table in place of the last day of the year",
    ),
    ("FIRSTNONBLANK/0-table", "a table of several columns"),
    ("ISSELECTEDMEASURE/min", "outside a calculation item"),
    ("LASTNONBLANK/0-table", "a table of several columns"),
    ("MAXA/0-measure", "a measure in place of a column"),
    ("MEDIAN/0-measure", "a measure in place of a column"),
    ("MINA/0-measure", "a measure in place of a column"),
    ("PERCENTILE.INC/0-measure", "a measure in place of a column"),
    ("SAMPLECARTESIANPOINTSBYCOVER/min", "refused"),
    (
        "OPENINGBALANCEYEAR/3-table",
        "a table in place of the last day of the year",
    ),
    ("SELECTEDMEASURE/none", "outside a calculation item"),
    ("SELECTEDMEASUREFORMATSTRING/none", "outside a calculation item"),
    ("SELECTEDMEASURENAME/none", "outside a calculation item"),
    (
        "TOCSV/max",
        "a table that holds dates, decimals and logical values",
    ),
    (
        "TOCSV/min",
        "a table that holds dates, decimals and logical values",
    ),
    (
        "TOJSON/max",
        "a table that holds dates, decimals and logical values",
    ),
    (
        "TOJSON/min",
        "a table that holds dates, decimals and logical values",
    ),
    ("TOPNSKIP/1-text", "a text as the rows to skip"),
    ("TOPNSKIP/max", "a number as `ties`"),
    ("USERNAME/many", "arguments documented nowhere"),
    ("USERNAME/none", "no user in the test"),
    ("USEROBJECTID/none", "refused"),
    ("USERPRINCIPALNAME/none", "no user in the test"),
    ("XNPV/min", "the first row is not the first date"),
    (
        "MATCHBY/max",
        "the engine refuses a relation its columns do not tell apart",
    ),
    (
        "NETWORKDAYS/max",
        "the engine refuses holidays of several columns",
    ),
];

/// The calls of the signature corpus (`crates/dax/tests/oracle/signatures.json`: the shortest and the
/// longest call of each function, and that call with one argument of another kind) on the model they
/// were recorded with: where the engine gave a value, BIcraft gives one, and an error where it gave
/// one, but for [`APART`]. A call over data that is not there is left out (none is: the model's date
/// table, a calculated one, is evaluated when a call reads it).
#[test]
fn a_call_has_a_value_where_the_engine_gave_one() {
    let corpus: Value =
        serde_json::from_str(include_str!("../../dax/tests/oracle/signatures.json")).expect("the corpus");
    let mut s = Session::new();
    s.model = Some(bicraft_tmsl::read(include_str!("../../dax/tests/oracle/model.bim")).expect("the model"));
    let (mut same, mut left_out, mut apart) = (0usize, 0usize, Vec::new());
    for p in corpus["probes"].as_array().expect("probes") {
        let text = |k: &str| p[k].as_str().unwrap_or_default();
        let (id, call) = (text("id"), text("expression"));
        if p["valid"] != true || p["evaluates"].is_null() || text("role") != "measure" {
            continue;
        }
        let q = format!("DEFINE MEASURE Sales[probe] = {call} EVALUATE ROW(\"x\", [probe])");
        match super::storage_tests::evaluate(&mut s, &q, true) {
            Err(e) if e.contains("data not available") => left_out += 1,
            got if got.is_ok() == (p["evaluates"] == true) => same += 1,
            got => apart.push((id.to_string(), format!("{call}: {got:?}"))),
        }
    }
    println!("{same} calls agree, {} do not, {left_out} left out", apart.len());
    let known = |id: &str| APART.iter().any(|(k, _)| *k == id);
    let new: Vec<_> = apart.iter().filter(|(id, _)| !known(id)).collect();
    assert!(new.is_empty(), "disagreements not listed: {new:#?}");
    let gone: Vec<_> = APART
        .iter()
        .filter(|(k, _)| !apart.iter().any(|(id, _)| id == k))
        .collect();
    assert!(gone.is_empty(), "listed, and they agree now: {gone:?}");
}

/// The numbers, texts and dates a formula seldom gets.
const ODD: &[&str] = &[
    "1/0",
    "-1/0",
    "0/0",
    "1E308",
    "-1E308",
    "1E-308",
    "0",
    "-1",
    "0.5",
    "1E10",
    "1E15",
    "BLANK()",
    "\"\"",
    "\"a\"",
    "TRUE()",
    "DATE(9999, 12, 31)",
    "DATE(100, 1, 1)",
    "2 * 4611686018427387904 - 1",
    "-2 * 4611686018427387904",
    "CURRENCY(922337203685477)",
];

/// Every function whose sample gives it constants, called with odd ones in their place: it answers, a
/// value or an error, and never fails inside nor goes on without end (this test would then not end
/// either).
#[test]
fn no_function_fails_or_goes_on_for_ever_on_odd_arguments() {
    let mut s = session();
    let mut r = super::storage_fuzz::Rng(0xF1_1E5);
    let mut asked = 0usize;
    let mut failed = Vec::new();
    for (name, call) in calls() {
        let (Some(Expr::Call { args, .. }), _) = bicraft_dax::parse_expression(call) else {
            continue;
        };
        let constant = |e: &Expr| match e {
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Date { .. }
            | Expr::Bool { .. }
            | Expr::Unary { .. } => true,
            Expr::Call { name, .. } => matches!(name.as_str(), "DATE" | "TRUE" | "FALSE" | "BLANK"),
            _ => false,
        };
        let spans: Vec<_> = args
            .iter()
            .flatten()
            .filter(|a| constant(a))
            .map(Expr::span)
            .collect();
        if spans.is_empty() || name.starts_with("INFO.") {
            continue;
        }
        for _ in 0..8 {
            let sure = r.below(spans.len() as u64) as usize;
            let mut text = call.to_string();
            for (i, at) in spans.iter().enumerate().rev() {
                if i == sure || r.chance(40) {
                    text.replace_range(at.start..at.end, r.pick::<&str>(ODD));
                }
            }
            asked += 1;
            if let Err(e) = super::storage_tests::evaluate(&mut s, &query_of(name, &text), true)
                && e.contains("internal")
            {
                failed.push(format!("{text}: {e}"));
            }
        }
    }
    assert!(asked > 1_000, "{asked} calls");
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
