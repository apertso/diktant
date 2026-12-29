//! One immutable paste decision per dictation. A slower response can only
//! supply a suggestion on that same history entry.
use super::{post, Event, Sender, Settings};
use diktant_core::editing::{self, Edited, Editor};
use std::sync::{mpsc, Arc, OnceLock};
use std::time::{Duration, Instant};

const REVIEW_LIMIT: Duration = Duration::from_secs(3);

fn auto_limit(text: &str) -> Duration {
    Duration::from_millis(editing::groq_budget_ms(text))
}

pub(super) struct Transcript {
    pub text: String,
    pub audio: Arc<[i16]>,
    pub seconds: f64,
    pub recognition: &'static str,
    pub stopped: Instant,
    pub recognizing: Instant,
}

struct Reply {
    finished: Instant,
    edit: Edited,
}

#[derive(Clone)]
pub(super) struct Draft {
    pub original: String,
    pub text: String,
    /// Kept in memory for the latest dictation only.
    pub audio: Option<Arc<[i16]>>,
    pub seconds: f64,
    pub note: String,
    pub recognition: &'static str,
    pub pasted: Option<Instant>,
    stopped: Instant,
    recognizing: Instant,
    editing: Instant,
    ready: Instant,
    editor: Editor,
    limit: Duration,
    late: bool,
    reply: Arc<OnceLock<Reply>>,
}

impl Draft {
    pub fn paste_notice(&self) -> String {
        if self.late { "Draft inserted · Check Home for edits".into() }
        else if self.note.is_empty() { String::new() }
        else { format!("Inserted · {}", self.note) }
    }

    pub fn suggestion(&self) -> Option<&str> {
        let result = &self.reply.get()?.edit;
        (self.late && result.issue.is_empty() && result.changed && result.text != self.text)
            .then_some(result.text.as_str())
    }

    pub fn rejected(&self) -> Option<&str> {
        self.reply.get()?.edit.rejected.as_deref()
    }

    pub fn timings(&self) -> serde_json::Value {
        let ms = |at: Instant| at.duration_since(self.stopped).as_millis();
        let reply = self.reply.get();
        let outcome = match reply {
            _ if self.editor == Editor::Raw => "off",
            None => "pending",
            Some(r) if r.edit.issue.starts_with("rewrite rejected") => "rejected",
            Some(r) if r.edit.issue == "editor timed out" => "timeout",
            Some(r) if !r.edit.issue.is_empty() => "error",
            Some(r) if !r.edit.changed || (self.late && r.edit.text == self.text) => "unchanged",
            Some(_) if self.late => "suggestion",
            Some(_) => "edited",
        };
        serde_json::json!({
            "capture_tail_ms": ms(self.recognizing),
            "recognition_ms": self.editing.duration_since(self.recognizing).as_millis(),
            "editor": match self.editor { Editor::Raw => "raw", Editor::Groq => "groq", Editor::Ollama => "ollama" },
            "editor_budget_ms": (self.editor == Editor::Groq).then(|| self.limit.as_millis().saturating_sub(ms(self.editing))),
            "editor_ms": reply.map(|r| r.finished.duration_since(self.editing).as_millis()),
            "editor_outcome": outcome,
            "editor_issue": reply.map(|r| &r.edit.issue),
            "missed_deadline": self.late,
            "stop_to_text_ms": ms(self.ready),
            "stop_to_paste_ms": self.pasted.map(ms),
        })
    }
}

pub(super) fn finish(transcript: Transcript, settings: Settings, tx: &Sender<Event>) -> Draft {
    finish_with(transcript, settings, tx, |source, editor, limit| {
        let key = (editor == Editor::Groq).then(super::store::groq_key).flatten().map(|k| k.0);
        editing::edit(source, editor, key.as_deref(), limit)
    })
}

fn finish_with(transcript: Transcript, settings: Settings, tx: &Sender<Event>,
               edit: impl FnOnce(&str, Editor, Option<Instant>) -> Edited + Send + 'static) -> Draft {
    let Transcript { text: original, audio, seconds, recognition, stopped, recognizing } = transcript;
    let editor = Editor::parse(&settings.editor);
    let editing = Instant::now();
    let limit = auto_limit(&original);
    let dictionary = settings.dictionary.into_iter().collect();
    let fallback = editing::substitute(&original, &dictionary);
    let source = original.clone();
    let run = move || {
        let limit = (editor == Editor::Groq).then(|| editing + REVIEW_LIMIT);
        let mut result = edit(&source, editor, limit);
        if result.changed { result.text = editing::substitute(&result.text, &dictionary); }
        result
    };
    let reply = if editor == Editor::Groq {
        cloud_reply(stopped + limit, tx, run)
    } else {
        let edit = run();
        Arc::new(OnceLock::from(Reply { finished: Instant::now(), edit }))
    };
    let on_time = reply.get().filter(|r| editor != Editor::Groq || r.finished <= stopped + limit);
    let (text, note) = match on_time.map(|r| &r.edit) {
        None => (fallback, "Kept draft · edit missed deadline".into()),
        Some(e) if !e.issue.is_empty() => (fallback, format!("Kept draft · {}", e.issue)),
        Some(e) if e.changed => (e.text.clone(), String::new()),
        Some(_) => (fallback, String::new()),
    };
    Draft {
        original, text, audio: Some(audio), seconds, recognition, note, stopped, recognizing, editing, editor, limit,
        ready: Instant::now(), pasted: None, late: on_time.is_none(), reply,
    }
}

// Keep a single request running for manual review. Its completion wakes the
// recorder until the paste cutoff, and only repaints Home after that.
fn cloud_reply(deadline: Instant, tx: &Sender<Event>, run: impl FnOnce() -> Edited + Send + 'static)
    -> Arc<OnceLock<Reply>> {
    let result = Arc::new(OnceLock::new());
    let slot = result.clone();
    let ui = tx.clone();
    let (wake, wait) = mpsc::channel();
    let spawned = std::thread::Builder::new().spawn(move || {
        let edit = run();
        let finished = Instant::now();
        let _ = slot.set(Reply { edit, finished });
        if wake.send(()).is_err() || finished > deadline { post(&ui, Event::ReviewReady); }
    });
    if spawned.is_err() || matches!(wait.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                                   Err(mpsc::RecvTimeoutError::Disconnected)) {
        let edit = Edited { issue: "editor unavailable".into(), ..Default::default() };
        let _ = result.set(Reply { edit, finished: Instant::now() });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript(text: &str, elapsed: Duration) -> Transcript {
        let stopped = Instant::now() - elapsed;
        Transcript { text: text.into(), audio: Arc::from([0i16; 4]), seconds: 20.46, recognition: "test", stopped, recognizing: stopped }
    }

    fn settings() -> Settings {
        let mut settings = Settings { editor: "groq".into(), ..Settings::default() };
        settings.dictionary.insert("atlas".into(), "Atlas".into());
        settings.dictionary.insert("send".into(), "Send via post".into());
        settings.dictionary.insert("post".into(), "mail".into());
        settings
    }

    fn changed(text: &str) -> Edited {
        Edited { text: text.into(), changed: true, ..Default::default() }
    }

    #[test]
    #[ignore = "sends synthetic dictations to Groq with the configured Windows key"]
    fn groq_question_intent() {
        let (key, _) = crate::store::groq_key().expect("Groq key required");
        let cases = [
            ("The ranger explained why the trail was closed?", "The ranger explained why the trail was closed."),
            ("Я выяснил, когда откроется каток?", "Я выяснил, когда откроется каток."),
            ("I packed the lantern? And the spare batteries.", "I packed the lantern and the spare batteries."),
            ("Мы посадили? Сирень вдоль забора.", "Мы посадили сирень вдоль забора."),
            ("Which platform does the night train leave from.", "Which platform does the night train leave from?"),
            ("Когда начнётся репетиция.", "Когда начнётся репетиция?"),
            ("Can you, um, can you check whether the tickets are refundable? Please don't cancel them.",
             "Can you check whether the tickets are refundable? Please don't cancel them."),
            ("Скажи, скажи, пожалуйста, есть ли места у окна? Пока ничего не бронируй.",
             "Скажи, пожалуйста, есть ли места у окна? Пока ничего не бронируй."),
            ("Could you bring the blue folder?", "Could you bring the blue folder?"),
            ("Ты забрал посылку?", "Ты забрал посылку?"),
            ("The gate is open?", "The gate is open?"),
            ("Ужин готов?", "Ужин готов?"),
            ("The gate is open.", "The gate is open."),
            ("Ужин готов.", "Ужин готов."),
            ("Please find out whether the pool is open.", "Please find out whether the pool is open."),
            ("Я знаю, где лежат ключи.", "Я знаю, где лежат ключи."),
            ("The courier said? The parcel would arrive tomorrow.", "The courier said the parcel would arrive tomorrow."),
            ("Мне сообщили? Что автобус задержится на 10 минут.", "Мне сообщили, что автобус задержится на 10 минут."),
            ("Do we need a permit. If so, where can we get one?", "Do we need a permit? If so, where can we get one?"),
            ("Нужен ли нам пропуск. Если да, где его получить?", "Нужен ли нам пропуск? Если да, где его получить?"),
            ("You're taking the last shift?", "You're taking the last shift?"),
            ("Вы уже в пути?", "Вы уже в пути?"),
            ("I asked if the room was available.", "I asked if the room was available."),
            ("Проверь, пожалуйста, осталась ли мука.", "Проверь, пожалуйста, осталась ли мука."),
            ("Hi, Jamie. Thanks for the invitation. I can join the workshop on Friday. Could you send me the address?",
             "Hi Jamie,\n\nThanks for the invitation. I can join the workshop on Friday. Could you send me the address?"),
            ("Здравствуйте, Анна! Получил счёт за ноябрь. Не могли бы вы отправить акт до пятницы?",
             "Здравствуйте, Анна!\n\nПолучил счёт за ноябрь. Не могли бы вы отправить акт до пятницы?"),
            ("Hey Ben, did we win?", "Hey Ben, did we win?"),
            ("Привет, Лена! Как дела?", "Привет, Лена! Как дела?"),
        ];
        let mut failures = 0;
        for (input, expected) in cases {
            let start = Instant::now();
            let result = editing::edit(input, Editor::Groq, Some(&key), Some(start + REVIEW_LIMIT));
            let ok = result.issue.is_empty() && result.text == expected;
            if !ok { failures += 1; }
            let outcome = if !result.issue.is_empty() { &result.issue[..] }
                else if result.changed { "edited" } else { "unchanged" };
            println!("{outcome} {} ms | {input} -> {}", start.elapsed().as_millis(), result.text);
            if !ok { println!("Expected: {expected}"); }
        }
        assert_eq!(failures, 0);
    }

    #[test]
    fn timely_cleanup_keeps_original_and_applies_dictionary() {
        let (tx, _) = mpsc::channel();
        let input = "Open the catalog, sorry, the atlas.";
        let draft = finish_with(transcript(input, Duration::ZERO), settings(), &tx, |s, editor, limit| {
            assert_eq!(s, "Open the catalog, sorry, the atlas.");
            assert_eq!(editor, Editor::Groq);
            assert!(limit.is_some());
            changed("Open the atlas.")
        });
        assert_eq!(draft.original, input);
        assert_eq!(draft.text, "Open the Atlas.");
        assert_eq!(draft.suggestion(), None);
        assert_eq!(draft.rejected(), None);
        assert_eq!(draft.timings()["editor_outcome"], "edited");
        assert_eq!(draft.timings()["missed_deadline"], false);
        assert!(draft.timings()["stop_to_paste_ms"].is_null());
    }

    #[test]
    fn deadline_preserves_separate_edit_outcomes_in_both_languages() {
        let cases = [
            ("Turn, turn the lights down.", "Turn the lights down.", "", "edited"),
            ("Завари чай, нет, кофе.", "Завари кофе.", "", "edited"),
            ("The library opens at noon.", "The library opens at noon.", "", "unchanged"),
            ("На балконе цветёт мята.", "На балконе цветёт мята.", "", "unchanged"),
            ("Pack 12 samples.", "Pack 12 samples.", "rewrite rejected · numbers changed", "rejected"),
            ("Верни 8 книг.", "Верни 8 книг.", "rewrite rejected · numbers changed", "rejected"),
            ("Close the gate.", "Close the gate.", "editor timed out", "timeout"),
            ("Проверь прогноз.", "Проверь прогноз.", "editor timed out", "timeout"),
        ];
        for (original, text, issue, outcome) in cases {
            let (tx, _) = mpsc::channel();
            let draft = finish_with(transcript(original, Duration::ZERO), settings(), &tx, move |_, _, _|
                Edited { text: text.into(), issue: issue.into(), changed: text != original, ..Default::default() });
            assert_eq!(draft.original, original);
            assert_eq!(draft.text, text);
            assert_eq!(draft.timings()["editor_outcome"], outcome);
            assert_eq!(draft.suggestion(), None);
        }
    }

    #[test]
    fn longer_text_waits_longer_for_its_edit() {
        let ms = |n: usize| auto_limit(&"я".repeat(n)).as_millis() as u64;
        assert_eq!((ms(0), ms(40)), (editing::GROQ_BUDGET_MS, editing::GROQ_BUDGET_MS));
        assert!(ms(40) < ms(130) && ms(130) < ms(250));
        assert_eq!((ms(400), ms(3000)), (2500, 2500));

        // The same reply time is on time for a long message and too late for a short one.
        let finish = |text: &str| {
            let (tx, _events) = mpsc::channel();
            finish_with(transcript(text, Duration::from_millis(1200)), settings(), &tx, |_, _, _| changed("Edited."))
        };
        let long = finish(&"word ".repeat(60));
        assert_eq!((long.text.as_str(), long.late), ("Edited.", false));
        assert!(finish("Short note.").late);
    }

    #[test]
    fn late_reply_stays_with_its_own_draft_and_never_changes_paste() {
        let (tx, events) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let input = "Send, send the atlas.";
        let mut draft = finish_with(transcript(input, auto_limit(input) - Duration::from_millis(30)), settings(), &tx,
            move |_, _, _| {
                gate.recv_timeout(Duration::from_secs(3)).unwrap();
                changed("Send the atlas.")
            });
        assert_eq!(draft.timings()["editor_outcome"], "pending");
        assert_eq!(draft.timings()["missed_deadline"], true);
        assert!(draft.ready >= draft.stopped + auto_limit(input));
        assert_eq!(draft.suggestion(), None);
        draft.pasted = Some(Instant::now());
        let paste = draft.timings()["stop_to_paste_ms"].clone();
        let newer = finish_with(transcript("Поезд прибыл.", Duration::ZERO), settings(), &tx,
            |s, _, _| Edited { text: s.into(), ..Default::default() });
        release.send(()).unwrap();
        assert!(matches!(events.recv_timeout(Duration::from_secs(2)), Ok(Event::ReviewReady)));
        assert_eq!(draft.text, "Send via post, Send via post the Atlas.");
        assert_eq!(draft.original, input);
        assert_eq!(draft.suggestion(), Some("Send via post the Atlas."));
        assert_eq!(draft.timings()["editor_outcome"], "suggestion");
        assert_eq!(draft.timings()["stop_to_paste_ms"], paste);
        assert_eq!(newer.text, "Поезд прибыл.");
        assert_eq!(newer.timings()["editor_outcome"], "unchanged");
        assert_eq!(newer.suggestion(), None);
    }

    #[test]
    fn late_rejections_and_timeouts_are_diagnostic_only() {
        for (issue, outcome) in [("rewrite rejected · numbers changed", "rejected"), ("editor timed out", "timeout"),
                                 ("", "unchanged")] {
            let (tx, events) = mpsc::channel();
            let draft = finish_with(transcript("Нужно 5 карт.", auto_limit("Нужно 5 карт.")), settings(), &tx, move |s, _, _| {
                let rejected = (outcome == "rejected").then(|| "Нужно 6 карт.".to_string());
                Edited { text: s.into(), issue: issue.into(), rejected, ..Default::default() }
            });
            assert!(matches!(events.recv_timeout(Duration::from_secs(2)), Ok(Event::ReviewReady)));
            assert_eq!(draft.text, draft.original);
            assert_eq!(draft.suggestion(), None);
            assert_eq!(draft.rejected(), (outcome == "rejected").then_some("Нужно 6 карт."));
            let timings = draft.timings();
            assert_eq!(timings["editor_outcome"], outcome);
            assert_eq!(timings["editor_budget_ms"], 0);
            assert_eq!(timings["editor_issue"], issue);
        }
    }
}
