//! What a visual says when the snapshot gives no values for it: that its data has not been read
//! yet, that the report has none yet, or that it failed, and why, in the words of the UI language.
//! Never a value: nothing here or elsewhere in the renderer makes one up (docs/dev/render.md, "A visual without its
//! data"). The HTML viewer's page says the same (`page.html`, `withoutData`).
//! Role: format visual warning

use serde_json::Value;

use crate::charts::Bx;
use crate::data::{self, Ctx, get, sk};

/// The languages of [`WORDS`], by their code (`ui.strings_language`).
const LANGUAGES: [&str; 9] = ["en", "fr", "de", "es", "it", "nl", "pt", "ja", "zh"];

/// Why a visual has no values, by the code of `data.cause`, with its key in `ui.strings` and its
/// words in [`LANGUAGES`].
const WORDS: [(&str, &str, [&str; 9]); 14] = [
    (
        "reading",
        "cause_reading",
        [
            "Its data has not been read yet.",
            "Ses données n'ont pas encore été lues.",
            "Seine Daten wurden noch nicht gelesen.",
            "Sus datos aún no se han leído.",
            "I suoi dati non sono ancora stati letti.",
            "De gegevens zijn nog niet gelezen.",
            "Seus dados ainda não foram lidos.",
            "データはまだ読み込まれていません。",
            "尚未读取其数据。",
        ],
    ),
    (
        "paused",
        "cause_paused",
        [
            "Its data has not been read: the visuals are paused.",
            "Ses données n'ont pas été lues : les visuels sont en pause.",
            "Seine Daten wurden nicht gelesen: Die Visuals sind angehalten.",
            "Sus datos no se han leído: los objetos visuales están en pausa.",
            "I suoi dati non sono stati letti: gli oggetti visivi sono in pausa.",
            "De gegevens zijn niet gelezen: de visuals zijn gepauzeerd.",
            "Seus dados não foram lidos: os visuais estão em pausa.",
            "ビジュアルが一時停止中のため、データは読み込まれていません。",
            "视觉对象已暂停，未读取其数据。",
        ],
    ),
    (
        "no_data",
        "cause_no_data",
        [
            "There is no data yet: refresh the report to load it.",
            "Il n'y a pas encore de données : actualisez le rapport pour les charger.",
            "Es gibt noch keine Daten: Aktualisieren Sie den Bericht, um sie zu laden.",
            "Aún no hay datos: actualice el informe para cargarlos.",
            "Non ci sono ancora dati: aggiornare il report per caricarli.",
            "Er zijn nog geen gegevens: vernieuw het rapport om ze te laden.",
            "Ainda não há dados: atualize o relatório para carregá-los.",
            "データがまだありません。レポートを更新すると読み込まれます。",
            "尚无数据：刷新报表即可加载。",
        ],
    ),
    // (the report has none yet, and its last refresh loaded none)
    (
        "refresh_failed",
        "cause_refresh_failed",
        [
            "There is no data yet: the last refresh failed.",
            "Il n'y a pas encore de données : la dernière actualisation a échoué.",
            "Es gibt noch keine Daten: Die letzte Aktualisierung ist fehlgeschlagen.",
            "Aún no hay datos: la última actualización falló.",
            "Non ci sono ancora dati: l'ultimo aggiornamento non è riuscito.",
            "Er zijn nog geen gegevens: de laatste vernieuwing is mislukt.",
            "Ainda não há dados: a última atualização falhou.",
            "データがまだありません。前回の更新に失敗しました。",
            "尚无数据：上次刷新失败。",
        ],
    ),
    (
        "refresh_file",
        "cause_refresh_file",
        [
            "There is no data yet: a file that the refresh reads was not found.",
            "Il n'y a pas encore de données : un fichier que l'actualisation doit lire est introuvable.",
            "Es gibt noch keine Daten: Eine Datei, die die Aktualisierung liest, wurde nicht gefunden.",
            "Aún no hay datos: no se encontró un archivo que lee la actualización.",
            "Non ci sono ancora dati: un file letto dall'aggiornamento non è stato trovato.",
            "Er zijn nog geen gegevens: een bestand dat de vernieuwing leest, is niet gevonden.",
            "Ainda não há dados: um arquivo lido pela atualização não foi encontrado.",
            "データがまだありません。更新で読み込むファイルが見つかりませんでした。",
            "尚无数据：找不到刷新要读取的文件。",
        ],
    ),
    (
        "memory",
        "cause_memory",
        [
            "Its data needs more memory than there is for it.",
            "Ses données demandent plus de mémoire qu'il n'y en a pour elles.",
            "Seine Daten brauchen mehr Arbeitsspeicher, als dafür verfügbar ist.",
            "Sus datos necesitan más memoria de la disponible.",
            "I suoi dati richiedono più memoria di quella disponibile.",
            "De gegevens hebben meer geheugen nodig dan er beschikbaar is.",
            "Seus dados precisam de mais memória do que a disponível.",
            "データに必要なメモリが足りません。",
            "其数据所需的内存超过可用内存。",
        ],
    ),
    // (under the limit that follows the machine: what it follows, and what gives it more)
    (
        "memory_machine",
        "cause_memory_machine",
        [
            "Its data needs more memory than the other programs leave. Close some of them to give it more.",
            "Ses données demandent plus de mémoire que les autres programmes n'en laissent. Fermez-en pour lui en donner davantage.",
            "Seine Daten brauchen mehr Arbeitsspeicher, als die anderen Programme übrig lassen. Schließen Sie einige davon, um mehr freizugeben.",
            "Sus datos necesitan más memoria de la que dejan los demás programas. Cierre algunos para darle más.",
            "I suoi dati richiedono più memoria di quella lasciata dagli altri programmi. Chiuderne alcuni per liberarne altra.",
            "De gegevens hebben meer geheugen nodig dan de andere programma's overlaten. Sluit er enkele om meer vrij te maken.",
            "Seus dados precisam de mais memória do que a deixada pelos outros programas. Feche alguns deles para liberar mais.",
            "データに必要なメモリが、ほかのプログラムが残しているメモリを超えています。いくつか終了すると、使えるメモリが増えます。",
            "其数据所需的内存超过其他程序留下的内存。关闭其中一些程序可腾出更多内存。",
        ],
    ),
    (
        "time",
        "cause_time",
        [
            "Its data takes too long to compute.",
            "Ses données sont trop longues à calculer.",
            "Die Berechnung seiner Daten dauert zu lange.",
            "Sus datos tardan demasiado en calcularse.",
            "Il calcolo dei suoi dati richiede troppo tempo.",
            "Het berekenen van de gegevens duurt te lang.",
            "O cálculo dos seus dados demora demais.",
            "データの計算に時間がかかりすぎます。",
            "其数据的计算耗时过长。",
        ],
    ),
    (
        "cancelled",
        "cause_cancelled",
        [
            "The reading of its data was cancelled.",
            "La lecture de ses données a été annulée.",
            "Das Lesen seiner Daten wurde abgebrochen.",
            "Se canceló la lectura de sus datos.",
            "La lettura dei suoi dati è stata annullata.",
            "Het lezen van de gegevens is geannuleerd.",
            "A leitura dos seus dados foi cancelada.",
            "データの読み込みは取り消されました。",
            "已取消读取其数据。",
        ],
    ),
    (
        "roles",
        "cause_roles",
        [
            "The security roles could not be applied.",
            "Les rôles de sécurité n'ont pas pu être appliqués.",
            "Die Sicherheitsrollen konnten nicht angewendet werden.",
            "No se pudieron aplicar los roles de seguridad.",
            "Non è stato possibile applicare i ruoli di sicurezza.",
            "De beveiligingsrollen konden niet worden toegepast.",
            "Não foi possível aplicar as funções de segurança.",
            "セキュリティ ロールを適用できませんでした。",
            "无法应用安全角色。",
        ],
    ),
    (
        "field",
        "cause_field",
        [
            "A field it uses cannot be found.",
            "Un champ qu'il utilise est introuvable.",
            "Ein verwendetes Feld wurde nicht gefunden.",
            "No se encuentra un campo que utiliza.",
            "Un campo che utilizza non è stato trovato.",
            "Een veld dat wordt gebruikt, is niet gevonden.",
            "Um campo que ele usa não foi encontrado.",
            "使用しているフィールドが見つかりません。",
            "找不到其使用的字段。",
        ],
    ),
    (
        "source",
        "cause_source",
        [
            "Its data source gave no answer.",
            "Sa source de données n'a pas répondu.",
            "Seine Datenquelle hat nicht geantwortet.",
            "Su origen de datos no respondió.",
            "La sua origine dati non ha risposto.",
            "De gegevensbron heeft niet geantwoord.",
            "Sua fonte de dados não respondeu.",
            "データ ソースから応答がありませんでした。",
            "其数据源没有响应。",
        ],
    ),
    (
        "unsupported",
        "cause_unsupported",
        [
            "BIcraft cannot compute its data.",
            "BIcraft ne sait pas calculer ses données.",
            "BIcraft kann seine Daten nicht berechnen.",
            "BIcraft no puede calcular sus datos.",
            "BIcraft non può calcolare i suoi dati.",
            "BIcraft kan de gegevens niet berekenen.",
            "O BIcraft não consegue calcular seus dados.",
            "BIcraft ではこのデータを計算できません。",
            "BIcraft 无法计算其数据。",
        ],
    ),
    (
        "fault",
        "cause_fault",
        [
            "A fault of BIcraft stopped it.",
            "Un défaut de BIcraft l'a interrompu.",
            "Ein Fehler von BIcraft hat es unterbrochen.",
            "Un fallo de BIcraft lo detuvo.",
            "Un difetto di BIcraft lo ha interrotto.",
            "Een fout in BIcraft heeft het gestopt.",
            "Uma falha do BIcraft o interrompeu.",
            "BIcraft の不具合により中断されました。",
            "BIcraft 的故障使其中断。",
        ],
    ),
];

/// Each cause's key in `ui.strings` with its words in language `code` (English for another one).
pub fn strings(code: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    let at = LANGUAGES.iter().position(|l| *l == code).unwrap_or(0);
    WORDS
        .iter()
        .filter_map(move |(_, key, words)| Some((*key, *words.get(at)?)))
}

/// The state of a visual that has fields and no values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Without {
    /// `error`, `pending` (not read yet) or `no_data` (the report has none yet).
    pub status: &'static str,
    cause: Option<&'static str>,
    /// The engine's own words, for the command's answer.
    pub reason: String,
}

/// Why visual `v` has no values; `None` when it has some, or binds no field (one whose fields its
/// reader may not see comes without them, in error).
pub(crate) fn why(v: &Value) -> Option<Without> {
    let d = get(v, "data");
    let status = sk(d, "status");
    let bound = data::arr(get(v, "fields")).iter().any(Value::is_object);
    if status == "ok" && !data::arr(get(d, "columns")).is_empty() || (!bound && status != "error") {
        return None;
    }
    let known = |code: &str| WORDS.iter().map(|w| w.0).find(|c| *c == code);
    let cause = known(sk(d, "cause")).or(match status {
        "" | "pending" => Some("reading"),
        "unavailable" => Some("no_data"),
        "unsupported" => Some("unsupported"),
        _ => None,
    });
    let reason = data::clip(sk(d, "reason"), 600);
    Some(Without {
        status: match cause {
            Some("reading" | "paused") => "pending",
            Some("no_data" | "refresh_failed" | "refresh_file") => "no_data",
            _ => "error",
        },
        cause,
        reason: if reason.is_empty() && d.is_null() {
            "its data was not read in the time given".into()
        } else {
            reason
        },
    })
}

impl Without {
    /// Why, in the UI language: the engine's words when they are of no known cause.
    pub fn words(&self, ctx: &Ctx<'_>) -> String {
        match (self.cause, ctx.engine_words) {
            (None, Some(say)) => data::clip(&say(&ctx.ui_lang, &self.reason), 400),
            _ => self.worded(|key, english| ctx.t(key, english)),
        }
    }

    fn worded(&self, t: impl Fn(&str, &str) -> String) -> String {
        let of = |c: &str| WORDS.iter().find(|w| w.0 == c);
        match self.cause.and_then(of) {
            Some((_, key, words)) => t(key, words.first().copied().unwrap_or_default()),
            None => data::clip(&self.reason, 400),
        }
    }
}

/// The headline of a visual in error.
pub(crate) const CANNOT_SHOW: (&str, &str) = ("visual_error", "This visual can't show its data");

/// What a snapshot's visual `v` says in place of its values, for who does not see it, in the words of
/// `strings` (the snapshot's `ui.strings`); `None` when it has some.
/// `say` says a sentence of the engine's in that language.
pub fn said(v: &Value, strings: &Value, say: impl Fn(&str) -> String) -> Option<String> {
    let mut lacks = why(v)?;
    if lacks.cause.is_none() {
        lacks.reason = say(&lacks.reason);
    }
    let t = |key: &str, english: &str| match sk(strings, key) {
        "" => english.to_string(),
        words => words.to_string(),
    };
    let words = lacks.worded(t);
    Some(if lacks.status == "error" {
        format!("{}. {words}", t(CANNOT_SHOW.0, CANNOT_SHOW.1))
    } else {
        words
    })
}

/// The fields visual `v` shows, by name, in one line.
pub(crate) fn fields(v: &Value) -> String {
    let mut names: Vec<&str> = Vec::new();
    for f in data::arr(get(v, "fields")).iter().take(60) {
        let name = [sk(f, "label"), sk(f, "name")]
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or_default();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    data::clip(&names.join(", "), 300)
}

/// Whether `b` has room for a word.
pub(crate) fn has_room(b: Bx) -> bool {
    b.w >= 24.0 && b.h >= 12.0
}
