use policy::history::{clean, file_day, split_url, visits};

#[test]
fn titles_attach_to_their_visit_and_bad_lines_are_skipped() {
    let text = r#"{"time":"09:00:01","tab":1,"kind":"visit","url":"https://www.khanacademy.org/math"}
not json
{"time":"09:00:02","tab":2,"kind":"blocked","url":"https://reddit.com/","text":"reddit.com is not on the list of allowed websites."}
{"time":"09:00:03","tab":1,"kind":"title","url":"https://www.khanacademy.org/math","text":"Math | Khan Academy"}
{"time":"09:00:04","tab":2,"kind":"title","url":"https://reddit.com/","text":"ignored: blocked pages keep no title"}
{"time":"09:00:05","tab":1,"kind":"title","url":"https://other.org/","text":"ignored: another page"}
"#;
    let v = visits(text);
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].title.as_deref(), Some("Math | Khan Academy"));
    assert_eq!(v[0].blocked, None);
    assert_eq!(v[1].title, None);
    assert_eq!(v[1].blocked.as_deref(), Some("reddit.com is not on the list of allowed websites."));
}

#[test]
fn clean_removes_escape_sequences_and_limits_length() {
    assert_eq!(clean("\x1b]0;evil\x07Title\x1b[31m  red\n", 100), "]0;evilTitle[31m red");
    assert_eq!(clean("a\u{202e}b", 10), "ab");
    assert_eq!(clean("abcdef", 3), "abc…");
    assert_eq!(clean("   ", 3), "");
}

#[test]
fn day_files_and_addresses() {
    assert_eq!(file_day("2026-12-02.jsonl"), Some("2026-12-02"));
    assert_eq!(file_day("../x.jsonl"), None);
    assert_eq!(file_day("2026-12-02.json"), None);
    assert_eq!(split_url("https://www.youtube.com/watch?v=abc"), ("youtube.com".into(), "/watch?v=abc".into()));
    assert_eq!(split_url("file:///etc/passwd"), ("file:///etc/passwd".into(), String::new()));
}
