//! `config` and environments.

use super::*;

#[test]
fn settings_are_not_supported() {
    let app = "config App\n  page_size : Int = 20\nend\n";
    for (i, code) in ["App.page_size", "ENV[\"A\"] ?? \"b\"", "Dzyga.env"]
        .iter()
        .enumerate()
    {
        let folder = save(&format!("settings_{i}"), &format!("{app}puts {code}"));
        let (status, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(status, Some(1), "{code}");
        assert!(
            errors.starts_with("a.dzg:4:6: not supported yet: "),
            "{code}\n{errors}"
        );
        assert!(!folder.join("a").exists(), "{code}");
    }
    let folder = save("settings_unread", &format!("{app}puts 1"));
    let (status, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(status, Some(0), "{errors}");
}
