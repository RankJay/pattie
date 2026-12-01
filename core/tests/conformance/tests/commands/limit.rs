//! The Device limit: 32 live at once, across all Owners (ADR 0030). The 32 is written
//! out, not read from PATTIE_MAX_DEVICES, so a wrong limit fails here.

use super::*;

/// Creates "Mic 0" to "Mic 31" for `owner`; each must succeed.
fn create_thirty_two(driver: &mut Harness, owner: pattie_conformance::OwnerRef) {
    for n in 0..32 {
        let created = driver.create_device(owner, PATTIE_KIND_MICROPHONE, &format!("Mic {n}"));
        assert!(created.is_ok(), "Mic {n}: {created:?}");
    }
}

#[test]
fn thirty_two_live_devices_are_accepted_and_a_thirty_third_is_rejected() {
    let (mut driver, owner) = greeted_driver();
    create_thirty_two(&mut driver, owner);

    let thirty_third = driver.create_device(owner, PATTIE_KIND_MICROPHONE, "One too many");

    assert_eq!(thirty_third, Err(PATTIE_ERR_TOO_MANY_DEVICES));
}

#[test]
fn closing_an_owner_of_thirty_two_devices_reports_all_thirty_two_removed() {
    // The shell's removed[] must hold every one.
    let (mut driver, leaving) = greeted_driver();
    create_thirty_two(&mut driver, leaving);

    let removed = driver.close(leaving);

    assert_eq!(removed, (1..=32).collect::<Vec<u32>>());
}
