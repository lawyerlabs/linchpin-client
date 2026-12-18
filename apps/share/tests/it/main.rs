//! Behaviour tests for the compose model. All data is synthetic.

use linchpin_share::composition::{Composition, EXPIRY_CHOICES, Error, NO_PASSWORD_WARNING, PasswordMode};
use linchpin_share_workflow::Result;
use linchpin_share_workflow::manifest::MAX_TOTAL;
use linchpin_share_workflow::wire::DEFAULT_EXPIRY;
use linchpin_share_workflow::workflow::Stage;

mod commands;
mod ui;

/// A deterministic counter source: each call hands out increasing bytes.
fn counter_rng(start: u8) -> impl FnMut(&mut [u8]) -> Result<()> {
    let mut counter = start;
    move |buf: &mut [u8]| {
        for b in buf.iter_mut() {
            *b = counter;
            counter = counter.wrapping_add(1);
        }
        Ok(())
    }
}

fn composition(seed: u8) -> Composition {
    Composition::new(&mut counter_rng(seed)).unwrap()
}

#[test]
fn a_new_composition_is_read_once_with_a_generated_password_and_no_warning() {
    let c = composition(1);
    assert!(c.workflow().options().read_once);
    assert_eq!(c.workflow().options().expires_in_secs, DEFAULT_EXPIRY);
    assert_eq!(c.password_mode(), PasswordMode::Generated);
    let pw = c.generated_password().unwrap();
    assert!(!pw.is_empty());
    assert_eq!(c.warning(), None);
}

#[test]
fn switching_to_reusable_turns_a_generated_password_off_and_back_renews_it() {
    let mut c = composition(2);
    let first = c.generated_password().unwrap().to_owned();

    c.set_read_once(false, &mut counter_rng(3)).unwrap();
    assert_eq!(c.password_mode(), PasswordMode::Off);
    assert_eq!(c.generated_password(), None);
    assert!(c.workflow().options().password.is_none());
    assert_eq!(c.warning(), Some(NO_PASSWORD_WARNING));

    c.set_read_once(true, &mut counter_rng(4)).unwrap();
    assert_eq!(c.password_mode(), PasswordMode::Generated);
    assert_ne!(c.generated_password().unwrap(), first);
    assert_eq!(c.warning(), None);
}

#[test]
fn a_custom_password_survives_switching_to_reusable() {
    let mut c = composition(5);
    c.set_custom_password("fold-lamp-rock", "fold-lamp-rock").unwrap();
    assert_eq!(c.password_mode(), PasswordMode::Custom);
    assert_eq!(c.generated_password(), None);

    c.set_read_once(false, &mut counter_rng(6)).unwrap();
    assert_eq!(c.password_mode(), PasswordMode::Custom);
    assert!(c.workflow().options().password.is_some());
    assert_eq!(c.warning(), None);
}

#[test]
fn mismatched_or_empty_custom_passwords_are_refused_and_keep_the_previous_choice() {
    let mut c = composition(7);
    c.set_custom_password("steady", "steady").unwrap();

    let err = c.set_custom_password("steady", "unsteady").unwrap_err();
    assert!(matches!(err, Error::PasswordMismatch));
    assert_eq!(c.password_mode(), PasswordMode::Custom);
    assert!(c.workflow().options().password.is_some());

    let err = c.set_custom_password("", "").unwrap_err();
    assert!(matches!(err, Error::EmptyPassword));
    assert_eq!(c.password_mode(), PasswordMode::Custom);
    assert!(c.workflow().options().password.is_some());
}

#[test]
fn review_reflects_the_options_and_an_option_change_returns_to_composing() {
    let mut c = composition(8);
    c.set_note("hello").unwrap();
    c.set_expiry(EXPIRY_CHOICES[0]).unwrap();
    c.set_read_once(false, &mut counter_rng(9)).unwrap();
    c.turn_password_off().unwrap();

    let review = c.review(MAX_TOTAL).unwrap();
    assert!(!review.read_once);
    assert!(!review.has_password);
    assert_eq!(review.expires_in_secs, EXPIRY_CHOICES[0]);
    assert!(matches!(c.workflow().stage(), Stage::Reviewed(_)));

    c.set_expiry(EXPIRY_CHOICES[1]).unwrap();
    assert!(matches!(c.workflow().stage(), Stage::Composing));
}

#[test]
fn an_invalid_expiry_is_refused() {
    let mut c = composition(10);
    let err = c.set_expiry(1234).unwrap_err();
    assert!(matches!(err, Error::InvalidExpiry));
    assert_eq!(c.workflow().options().expires_in_secs, DEFAULT_EXPIRY);
}

#[test]
fn debug_output_never_contains_the_generated_password() {
    let c = composition(11);
    let password = c.generated_password().unwrap().to_owned();
    let text = format!("{c:?}");
    assert!(!text.contains(&password));
}
