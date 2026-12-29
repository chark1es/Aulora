use super::*;

const NOW: &str = "2027-01-15T08:00:00.000Z";
const LATER: &str = "2027-02-15T08:00:00.000Z";
const HOLDER: &str = "mira@example.test";

fn user(name: &str) -> Grantee {
    Grantee::User(format!("{name}@example.test"))
}

fn permission(id: &str, who: Grantee, role: Role) -> Permission {
    Permission {
        id: id.into(),
        who,
        role,
        expires: None,
        inherited: false,
        discoverable: false,
    }
}

fn until(mut permission: Permission, time: &str) -> Permission {
    permission.expires = Some(time.into());
    permission
}

fn on(original: &[Permission], copy: &[Permission], ours: &[&str]) -> Difference {
    let ours: Vec<String> = ours.iter().map(|id| (*id).to_owned()).collect();
    compare(&wanted(original, HOLDER, NOW), copy, &ours, HOLDER, NOW)
}

#[test]
fn direct_inherited_and_group_readers_all_count() {
    let group = Grantee::Group("team@example.test".into());
    let original = [
        permission("1", user("mira"), Role::Owner),
        permission("2", user("theo"), Role::Reader),
        Permission {
            inherited: true,
            ..permission("3", user("vera"), Role::Commenter)
        },
        permission("4", group.clone(), Role::Reader),
    ];
    let who: Vec<Grantee> = wanted(&original, HOLDER, NOW)
        .into_iter()
        .map(|a| a.who)
        .collect();
    assert_eq!(who.len(), 3, "the holder has the copy already");
    assert!(who.contains(&group) && who.contains(&user("vera")));
}

#[test]
fn nobody_gets_more_than_writing_on_the_copy() {
    for role in [Role::Owner, Role::Organizer, Role::FileOrganizer] {
        let original = [permission("1", user("theo"), role)];
        assert_eq!(wanted(&original, HOLDER, NOW)[0].role, Role::Writer);
    }
}

#[test]
fn the_strongest_of_a_persons_grants_counts_once() {
    let original = [
        permission("1", user("theo"), Role::Reader),
        until(permission("2", user("theo"), Role::Writer), LATER),
    ];
    let wanted = wanted(&original, HOLDER, NOW);
    assert_eq!(wanted.len(), 1);
    assert_eq!(wanted[0].role, Role::Writer);
    assert_eq!(wanted[0].expires.as_deref(), Some(LATER));
}

#[test]
fn what_is_over_or_unreadable_gives_nothing() {
    for time in [NOW, "2026-01-01T00:00:00Z", "some day"] {
        let original = [until(permission("1", user("theo"), Role::Reader), time)];
        assert!(wanted(&original, HOLDER, NOW).is_empty(), "{time}");
    }
}

#[test]
fn equal_access_needs_the_same_end() {
    let original = [until(permission("1", user("theo"), Role::Reader), LATER)];
    let copy = |time: &str| [until(permission("c", user("theo"), Role::Reader), time)];
    assert!(on(&original, &copy("2027-02-15T09:00:00+01:00"), &["c"]).equal());
    let longer = on(&original, &copy("2027-03-15T08:00:00Z"), &["c"]);
    assert_eq!(
        longer.repairs[0],
        Repair::Remove("c".into()),
        "removed first"
    );
    assert!(matches!(longer.repairs[1], Repair::Grant(_)));
    let forever = [permission("c", user("theo"), Role::Reader)];
    assert!(!on(&original, &forever, &["c"]).equal());
}

#[test]
fn a_grant_that_somebody_else_made_is_reported_and_not_removed() {
    let copy = [permission("x", user("stranger"), Role::Reader)];
    let found = on(&[], &copy, &[]);
    assert!(found.repairs.is_empty());
    assert_eq!(found.foreign[0].who, user("stranger"));
    assert!(!found.equal());
    let ours = on(&[], &copy, &["x"]);
    assert_eq!(ours.repairs, [Repair::Remove("x".into())]);
}

#[test]
fn a_missing_reader_is_no_equality_either() {
    let original = [permission("1", user("theo"), Role::Reader)];
    let found = on(&original, &[], &[]);
    assert_eq!(found.repairs.len(), 1);
    assert!(!found.equal());
}

#[test]
fn two_without_an_address_are_not_the_same_reader() {
    let unnamed = |id: &str| permission(id, Grantee::Unnamed(id.into()), Role::Reader);
    let other = on(&[unnamed("1")], &[unnamed("2")], &[]);
    assert!(other.unnamed && !other.equal());
    assert!(other.repairs.is_empty(), "nobody can be given it");
    assert_eq!(other.foreign[0].who, Grantee::Unnamed("2".into()));
    let missing = on(&[unnamed("1")], &[], &[]);
    assert!(missing.unnamed && !missing.equal());
    assert!(on(&[unnamed("1")], &[unnamed("1")], &[]).equal());
}

#[test]
fn the_next_look_is_at_the_first_end() {
    let original = [
        until(permission("1", user("theo"), Role::Reader), LATER),
        until(
            permission("2", user("vera"), Role::Reader),
            "2027-01-16T08:00:00Z",
        ),
    ];
    let wanted = wanted(&original, HOLDER, NOW);
    assert_eq!(next_expiry(&wanted), Some(1_800_086_400_000));
}
