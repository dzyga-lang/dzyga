//! `shared`.

use super::*;

#[test]
fn shared_table() {
    for code in ["Hits[\"a\"] = 1", "Hits.update(\"a\") { |old| 1 }"] {
        let text = format!("shared Hits : Table(String, Int)\n{code}\n");
        let folder = save_project("build_shared_table", &[("a.dzg", text.as_bytes())]);
        let (code, out, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!((code, &*out), (Some(1), ""), "{errors}");
        assert!(errors.contains("shared table `Hits`"), "{errors}");
        assert_eq!(errors.matches("not supported yet").count(), 1, "{errors}");
    }
    // A table that nobody uses is not in the way.
    let text = "shared Hits : Table(String, Int)\nputs 1\n";
    let folder = save_project("build_unused_table", &[("a.dzg", text.as_bytes())]);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]).0, Some(0));
    assert_eq!(program(&folder, "a"), done("1\n"));
}
