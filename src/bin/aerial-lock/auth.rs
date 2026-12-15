//! Password check through PAM, off the UI thread.

use pam_client::{conv_mock::Conversation, Context, Flag};

/// The hyprlock service already exists on any machine with hyprlock, and is the
/// same stack a screen locker should use: system-auth via the login rules.
const SERVICE: &str = "hyprlock";

pub fn check(user: &str, password: &str) -> Result<(), String> {
	let conv = Conversation::with_credentials(user, password);
	let mut ctx = Context::new(SERVICE, Some(user), conv).map_err(|e| e.to_string())?;
	// Authentication only, as hyprlock does: the hyprlock service has no
	// account section, so acct_mgmt falls to /etc/pam.d/other and is denied.
	ctx.authenticate(Flag::NONE).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
	/// One deliberately wrong password: the PAM wiring must report failure,
	/// not panic or hang. (Counts as one failed attempt for faillock.)
	#[test]
	#[ignore]
	fn wrong_password_fails() {
		let user = std::env::var("USER").unwrap();
		assert!(super::check(&user, "definitely-not-the-password-aerial").is_err());
	}
}
