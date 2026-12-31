use super::*;

fn completed(result: Result<(bool, Vec<String>)>) -> JobStatus {
    let mut job = JobStatus::default();
    job.begin("Restaurando");
    job.finish_restore(result, vec!["Restauração confirmada".into()]);
    assert!(!job.running && job.step.is_empty());
    job
}

#[test]
fn restoration_notices_require_records_and_a_clean_result() {
    let empty = completed(Ok((false, vec![])));
    assert!(empty.notices.is_empty());
    assert!(empty.last_ok.unwrap().contains("no pending restoration records"));

    let skipped = completed(Ok((true, vec!["UI.wad.client".into()])));
    assert!(skipped.last_ok.is_none() && skipped.notices.is_empty());
    assert!(skipped.warnings[0].contains("Riot Client"));
    assert_eq!(skipped.warnings[1], "UI.wad.client");

    let failed = completed(Err(anyhow::anyhow!("backup ilegível")));
    assert!(failed.last_ok.is_none() && failed.notices.is_empty());
    assert_eq!(failed.problems[0].details, "backup ilegível");

    let clean = completed(Ok((true, vec![])));
    assert!(clean.last_ok.is_some());
    assert_eq!(clean.notices, ["Restauração confirmada"]);
}
