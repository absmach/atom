use super::*;

const MODELS: &str = r#"
entity Note in [Tenant] { tenant: Tenant, text: String };
action "close" appliesTo { principal: [Human], resource: [Note] };
"#;
const SETTINGS: &str = r#"
[operations."Note.close"]
result = "Note"
handler = "operations/close.ts#close"
"#;

/// What Atom says of a project whose operation is `script`.
async fn says(name: &str, script: &str) -> Result<Operations, String> {
    let dir = std::env::temp_dir().join(format!("atom-js-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("operations")).expect("folder");
    std::fs::write(dir.join("proton.toml"), SETTINGS).expect("settings");
    std::fs::write(dir.join("operations/close.ts"), script).expect("script");
    atom_app::testing::project_with(&dir, MODELS, "").expect("project");
    let app = App::load(&dir).expect("app");
    let done = with_scripts(&app, Operations::new()).await;
    let _ = std::fs::remove_dir_all(&dir);
    done.inspect(|all| all.check(&app).expect("registered"))
}

#[tokio::test]
async fn a_script_that_cannot_run_stops_atom_from_starting() {
    let good = "export const close = async ({ target }: { target: string }) => target";
    assert!(says("good", good).await.is_ok());
    let refused = |name: &'static str, script: &'static str| async move {
        says(name, script).await.map(drop).expect_err("refused")
    };
    // One that only running tells: the others are refused before.
    let value = "const all = { close: 1 }\nexport const close = all.close";
    let e = refused("value", value).await;
    assert!(e.contains("`close` is no function"), "{e}");
    // The place is the one in the file, not in what runs.
    let thrown = "interface A {\n  a: string\n}\ntype B = A\nconst of: B | undefined = undefined\nexport const close = (of as any).a.b\n";
    let e = refused("thrown", thrown).await;
    assert!(e.contains("operations/close.ts:6:"), "{e}");
    let e = refused(
        "spins",
        "for (;;) {}\nexport const close = async () => \"\"",
    )
    .await;
    assert!(e.contains("did not load in time"), "{e}");
}
