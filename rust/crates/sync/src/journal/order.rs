use super::*;

#[test]
fn retries_share_a_deadline_and_reconnect_drains_in_order() -> Result<()> {
    let dir = tests::profile();
    let mut j = Journal::open(&dir, "https://fixture.test".into(), "mira")?;
    let ids = ["third", "first", "second"];
    for id in ids {
        j.enqueue(id.into(), id.into(), None)?;
        assert_eq!(j.due(1)?.unwrap().len(), 1);
    }
    let order = |commands: Vec<Command>| {
        commands
            .into_iter()
            .map(|cmd| {
                let Command::Send(send) = cmd else {
                    panic!("expected send")
                };
                send.id
            })
            .collect::<Vec<_>>()
    };
    let deadline = j.retry.unwrap();
    assert!(j.batch(deadline - Duration::from_nanos(1)).is_empty());
    assert_eq!(order(j.batch(deadline)), ids);
    assert_eq!(order(j.batch(deadline + Duration::from_millis(801))), ids);
    j.authorize()?;
    assert_eq!(order(j.due(1)?.unwrap()), ids);
    fs::remove_dir_all(dir)?;
    Ok(())
}
