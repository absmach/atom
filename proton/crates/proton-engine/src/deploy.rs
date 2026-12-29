//! `atom deploy`: the files that run the app in production with Docker
//! Compose. PostgreSQL, Atom on the project's folder, which applies the
//! migrations as it starts, and the app's UI, built with the commands of
//! `ui/ui.toml` and served by Caddy, which forwards `/atom/` to Atom as
//! `atom run` does, with the services of the project's own `compose.yaml`,
//! which stays where they are written. Nothing is started: the files are written for a person
//! to read, keep and run.

use crate::docker_pg::{IMAGE as PG_IMAGE, SHARED_MEMORY};
use crate::migrations;
use crate::run::compose as beside;
use crate::stack::NODE;
use crate::ui::settings::Settings;
use crate::CLI;
use anyhow::{bail, Context as _, Result};
use base64::Engine as _;
use proton_core::atom;
use proton_core::project;
use proton_core::settings::Setting;
use proton_core::sql::Dialect;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// The Atom image to run, when `ATOM_IMAGE` names none.
pub const ATOM_IMAGE: &str = crate::run::process::IMAGE;
/// Where Atom's files are kept in the container: the image's own place.
const DATA: &str = "/app/data";

/// Where the UI's build puts its files, unless said otherwise.
pub const UI_OUT: &str = "dist";

/// What was written, and what was kept as it was.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Written {
    pub dir: PathBuf,
    pub wrote: Vec<String>,
    /// `.env`, once it is there: its secrets are the deployment's.
    pub kept: Vec<String>,
    /// Whether the app's UI is part of it.
    pub ui: bool,
    /// The operation that needs events, while nothing says where they go.
    pub events_for: Option<String>,
    /// The settings of the app that nothing says yet, and have no default.
    pub unset: Vec<String>,
    /// Which app it runs, as Atom says it in `/health`.
    pub app: String,
}

/// Write the deployment of the project in `dir` to `out`, a folder of the
/// project (`deploy/`). `ui_out` is where the UI's build puts its files,
/// relative to `ui/`. `without` names the optional parts of Atom the app
/// leaves out on purpose (`ATOM_APP_WITHOUT`).
pub fn write(dir: &Path, out: &Path, ui_out: &str, without: &[String]) -> Result<Written> {
    let p = crate::operations::load(dir).with_context(|| format!("reading {}", dir.display()))?;
    if let Some(d) = crate::operations::stops(&p) {
        bail!("Atom would not start with it: {d}");
    }
    let schema = p
        .schema
        .as_ref()
        .with_context(|| format!("the sources do not compile: `{CLI} check` says what is wrong"))?;
    refuse_incomplete(schema, without)?;
    let m = migrations::load(dir, schema, Dialect::Postgres)?;
    if m.files.is_empty() {
        bail!("there are no PostgreSQL migrations: `{CLI} migrate --dialect postgres` writes them");
    }
    if let Some(why) = m.left_to_review() {
        bail!("{why}: Atom would not start with it");
    }
    if !m.up_to_date() {
        bail!("the PostgreSQL migrations are behind the model: `{CLI} migrate --dialect postgres` writes what is missing");
    }
    if let Some(d) = &m.draft {
        bail!(
            "{} is a draft that still follows the model: `{CLI} migrate --dialect postgres --finish` keeps it as it is",
            d.file
        );
    }
    let ui = has_ui(dir);
    let settings = Settings::load(dir)?;
    if ui && settings.build.trim().is_empty() {
        bail!("ui/ui.toml has no `build` command: say how the UI is built, or skip the UI");
    }
    if ui_out.is_empty() || ui_out.contains("..") || Path::new(ui_out).is_absolute() {
        bail!("the UI's build is to be a folder inside ui/, not `{ui_out}`");
    }
    let from = relative(out, dir)?;
    let all = beside::read(dir)?.all;
    let own = own(&all, dir, &from)?;
    let needs = (p.operations.iter()).find(|of| of.requires_events && !says(&all, EVENTS));
    let asked: Vec<&Setting> = (p.settings.iter())
        .filter(|of| !says(&all, &of.name))
        .collect();
    let name = dir
        .canonicalize()?
        .file_name()
        .map(|n| compose_name(&n.to_string_lossy()))
        .unwrap_or_else(|| "app".into());

    std::fs::create_dir_all(out)?;
    let app = project::digest(dir)?;
    let mut written = Written {
        dir: out.to_path_buf(),
        ui,
        app: app.clone(),
        ..Written::default()
    };
    let mut put = |file: &str, text: String| -> Result<()> {
        std::fs::write(out.join(file), text).with_context(|| format!("writing {file}"))?;
        written.wrote.push(file.into());
        Ok(())
    };
    let at = relative(dir, out)?;
    let text = compose(
        &name,
        &app,
        &from,
        &at,
        ui,
        without,
        &own,
        &from_env(needs.is_some(), &asked),
    );
    put("compose.yml", text)?;
    put(".gitignore", ".env\n".into())?;
    if ui {
        put("Caddyfile", CADDYFILE.into())?;
        put("web.Dockerfile", dockerfile(&settings, &at, ui_out))?;
        put("web.Dockerfile.dockerignore", ignore(&at, ui_out))?;
    }
    let env = out.join(".env");
    if env.exists() {
        written.kept.push(".env".into());
    } else {
        std::fs::write(&env, secrets()?).context("writing .env")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o600))?;
        }
        written.wrote.push(".env".into());
    }
    let set = std::fs::read_to_string(&env).context("reading .env")?;
    let set: Vec<&str> = (set.lines())
        .filter_map(|l| l.trim().split_once('='))
        .filter(|(_, is)| !is.trim().is_empty())
        .map(|(name, _)| name.trim())
        .collect();
    written.events_for = needs
        .filter(|_| !set.contains(&EVENTS))
        .map(|of| of.name.clone());
    written.unset = (asked.iter())
        .filter(|of| of.default.is_none() && !set.contains(&of.name.as_str()))
        .map(|of| of.name.clone())
        .collect();
    Ok(written)
}

/// Where Atom sends events, and with it, that it does.
pub const EVENTS: &str = "ATOM_EVENTS_AMQP_URL";

/// Whether superadmins may read as a user.
const VIEW_AS: &str = "ATOM_VIEW_AS_ENABLED";

/// Whether the project's own `compose.yaml` lets superadmins read as a user,
/// which the app's rules have no say in.
pub fn views_as(dir: &Path) -> Result<bool> {
    let all = beside::read(dir)?.all;
    let said = &all["services"]["atom"]["environment"][VIEW_AS];
    Ok(match said.as_str() {
        Some(said) => !matches!(said.trim(), "" | "false" | "0"),
        None => said.as_bool().unwrap_or(false),
    })
}

/// Whether the project's own `compose.yaml` gives Atom the variable `name`. One
/// without a value, or with an empty one, is not said there.
fn says(all: &Value, name: &str) -> bool {
    let said = all["services"]["atom"]["environment"][name].as_str();
    said.is_some_and(|is| !is.trim().is_empty())
}

/// What Atom takes from `.env` for the app's own code. Docker Compose does not
/// start while one is missing that has to be there.
fn from_env(events: bool, settings: &[&Setting]) -> String {
    let mut out = String::new();
    let mut line = |name: &str, needed: bool| {
        let or = if needed { ":?set it in .env" } else { ":-" };
        out.push_str(&format!("      {name}: ${{{name}{or}}}\n"));
    };
    if events {
        line(EVENTS, true);
    }
    for of in settings {
        line(&of.name, of.default.is_none());
    }
    match out.is_empty() {
        true => out,
        false => format!("      # What the code of the app's operations needs.\n{out}"),
    }
}

/// Write what builds and serves the UI alone to `at`, a folder of the project:
/// the Dockerfile, as seen from the project.
pub fn write_web(dir: &Path, at: &str) -> Result<String> {
    let settings = Settings::load(dir)?;
    let file = format!("{at}/web.Dockerfile");
    std::fs::create_dir_all(dir.join(at))?;
    std::fs::write(dir.join(at).join("Caddyfile"), CADDYFILE)?;
    std::fs::write(dir.join(&file), dockerfile(&settings, at, UI_OUT))?;
    std::fs::write(dir.join(format!("{file}.dockerignore")), ignore(at, UI_OUT))?;
    Ok(file)
}

/// Atom in production starts only an app that declares what Atom's own
/// APIs check, but for the optional parts it leaves out by name; it would
/// refuse this one, so nothing is written.
fn refuse_incomplete(schema: &proton_core::Schema, without: &[String]) -> Result<()> {
    let refused = atom::refused(schema, without)
        .map_err(|f| anyhow::anyhow!("--without names `{f}`, not one of {:?}", atom::FEATURES))?;
    if refused.is_empty() {
        return Ok(());
    }
    let list: String = refused.iter().map(|r| format!("\n  {r}")).collect();
    let optional: Vec<&str> = (atom::FEATURES.into_iter())
        .filter(|f| refused.iter().any(|r| r.feature() == Some(f)))
        .collect();
    let leave = if optional.is_empty() {
        String::new()
    } else {
        format!(
            ", or leave out what is optional on purpose with --without {}",
            optional.join(",")
        )
    };
    bail!(
        "Atom in production would refuse this app: it does not declare{list}\n\
         Declare them in the rules{leave}. `{CLI} check` lists them too."
    )
}

/// Whether the app has a UI of its own to deploy.
fn has_ui(dir: &Path) -> bool {
    let ui = dir.join("ui");
    !dir.join(".proton/ui-skipped").exists() && ui.join("package.json").is_file()
}

/// A name Compose takes: lower case letters, digits, `-` and `_`.
fn compose_name(name: &str) -> String {
    let n: String = name
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let n = n.trim_matches('-').to_string();
    if n.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        n
    } else {
        format!("app-{n}").trim_end_matches('-').into()
    }
}

/// `to` as seen from `from`, both folders: `..` for the project from its
/// `deploy/`.
fn relative(from: &Path, to: &Path) -> Result<String> {
    std::fs::create_dir_all(from)?;
    let (from, to) = (from.canonicalize()?, to.canonicalize()?);
    let common = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    let up = from.components().count() - common;
    let down: Vec<_> = to.components().skip(common).collect();
    let mut parts: Vec<String> = vec!["..".into(); up];
    parts.extend(
        down.iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Ok(if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    })
}

/// What the project's own `compose.yaml` adds, as text of the deployment's.
#[derive(Default)]
struct Own {
    /// Under `atom`, what to take from there.
    atom: String,
    services: String,
    volumes: String,
    /// The networks and the like they name.
    others: String,
}

/// `all` is the file as Docker Compose reads it, in `dir`, which is `project`
/// as seen from the deployment.
fn own(all: &Value, dir: &Path, project: &str) -> Result<Own> {
    let of = |section: &str| all[section].as_object().into_iter().flatten();
    let take = |service: &str| {
        let file = format!("{project}/{}", beside::FILE);
        format!("    extends:\n      file: {file}\n      service: {service}\n")
    };
    let mut own = Own::default();
    for (name, _) in of("services") {
        match name.as_str() {
            "atom" => own.atom = take(name),
            // For the UI's development server, which is not deployed.
            "web" => {}
            _ => own.services += &format!("  {name}:\n{}\n", take(name)),
        }
    }
    let here = format!("{}/", dir.canonicalize()?.display());
    // Without the name it has beside `atom run`, and with its files where
    // the deployment finds them.
    let plain = |said: &Value| {
        let mut said = said.as_object().cloned().unwrap_or_else(Map::new);
        let named = |n: &Value| n.as_str().is_some_and(|n| n.starts_with("proton-"));
        said.retain(|key, v| !(key == "name" && named(v)));
        if let Some(Value::String(file)) = said.get_mut("file") {
            if let Some(inside) = file.strip_prefix(&here) {
                *file = format!("{project}/{inside}");
            }
        }
        Value::Object(said)
    };
    for section in ["volumes", "networks", "secrets", "configs"] {
        let mut text = String::new();
        for (name, said) in of(section).filter(|(name, _)| *name != "default") {
            let taken = section == "volumes" && ["postgres", "files"].contains(&name.as_str());
            if taken {
                let file = beside::FILE;
                bail!("{file}: the deployment has a volume `{name}`: give yours another name");
            }
            text += &format!("  {name}: {}\n", plain(said));
        }
        match section {
            "volumes" => own.volumes = text,
            _ if text.is_empty() => {}
            _ => own.others += &format!("\n{section}:\n{text}"),
        }
    }
    Ok(own)
}

/// `project` is the project seen from the deployment's folder, `deploy` that
/// folder seen from the project, where the UI's build starts.
#[allow(clippy::too_many_arguments)]
fn compose(
    name: &str,
    app: &str,
    project: &str,
    deploy: &str,
    ui: bool,
    without: &[String],
    own: &Own,
    code: &str,
) -> String {
    let atom_port = if ui {
        // The console and the API, on this machine only: the UI forwards
        // what it needs.
        "\"127.0.0.1:${CONSOLE_PORT:-8080}:8080\""
    } else {
        "\"${ATOM_PORT:-8080}:8080\""
    };
    let web = if ui {
        "  web:\n    build:\n      context: PROJECT\n      dockerfile: DEPLOY/web.Dockerfile\n    depends_on:\n      atom:\n        condition: service_healthy\n    ports:\n      - \"${WEB_PORT:-8000}:80\"\n    restart: unless-stopped\n\n"
    } else {
        ""
    };
    format!(
        "# The app in production, made by `{CLI} deploy`: PostgreSQL, and Atom on\n\
         # the project, which applies its migrations as it starts.{about} The\n\
         # secrets are in .env, kept out of git.\n\
         #\n\
         #   docker compose up -d --build\n\
         #\n\
         # Atom refuses to start while the app leaves out what it needs, such as who\n\
         # may make a tenant: `docker compose logs atom` says what. Run `{CLI} deploy`\n\
         # again after the project changes; .env stays as it is.\n\
         name: {name}\n\
         services:\n\
         \x20 postgres:\n\
         \x20   image: {PG_IMAGE}\n\
         \x20   # For queries that several processes share; Docker gives 64 MB.\n\
         \x20   shm_size: {SHARED_MEMORY}\n\
         \x20   environment:\n\
         \x20     POSTGRES_USER: atom\n\
         \x20     POSTGRES_PASSWORD: ${{POSTGRES_PASSWORD:?set it in .env}}\n\
         \x20     POSTGRES_DB: atom\n\
         \x20   volumes:\n\
         \x20     - postgres:/var/lib/postgresql\n\
         \x20   healthcheck:\n\
         \x20     test: [\"CMD-SHELL\", \"pg_isready -U atom -d atom\"]\n\
         \x20     interval: 5s\n\
         \x20     timeout: 5s\n\
         \x20     retries: 10\n\
         \x20   restart: unless-stopped\n\
         \n\
         \x20 atom:\n\
         {extends}\
         \x20   image: ${{ATOM_IMAGE:-{ATOM_IMAGE}}}\n\
         \x20   # Which app this is. Atom reads it as it starts: with another one here,\n\
         \x20   # Docker Compose starts it anew.\n\
         \x20   labels:\n\
         \x20     atom.app: \"{app}\"\n\
         \x20   depends_on:\n\
         \x20     postgres:\n\
         \x20       condition: service_healthy\n\
         \x20   environment:\n\
         \x20     DATABASE_URL: postgres://atom:${{POSTGRES_PASSWORD}}@postgres:5432/atom\n\
         \x20     LISTEN_ADDR: 0.0.0.0:8080\n\
         \x20     ATOM_APP_DIR: /app/project\n\
         {without}\
         {code}\
         \x20     ADMIN_SECRET: ${{ADMIN_SECRET:?set it in .env}}\n\
         \x20     ATOM_KEY_ENCRYPTION_KEY: ${{ATOM_KEY_ENCRYPTION_KEY:?set it in .env}}\n\
         \x20     ATOM_PKI_CA_KEY_ENCRYPTION_KEY: ${{ATOM_PKI_CA_KEY_ENCRYPTION_KEY:?set it in .env}}\n\
         \x20     # The UI renews a session that ran out by its cookie.\n\
         \x20     ATOM_REFRESH_TOKENS_ENABLED: \"true\"\n\
         \x20     ATOM_AUTH_COOKIE_SECURE: ${{ATOM_AUTH_COOKIE_SECURE:-false}}\n\
         \x20     ATOM_STORAGE_BACKEND: local\n\
         \x20     ATOM_STORAGE_LOCAL_PATH: {DATA}/files\n\
         \x20   volumes:\n\
         \x20     - {project}:/app/project:ro\n\
         \x20     - files:{DATA}\n\
         \x20   ports:\n\
         \x20     - {atom_port}\n\
         \x20   restart: unless-stopped\n\
         \n\
         {web}\
         {services}\
         volumes:\n\
         \x20 postgres:\n\
         \x20 files:\n\
         {volumes}{others}",
        extends = own.atom,
        services = own.services,
        volumes = own.volumes,
        others = own.others,
        about = if ui {
            "\n# The UI is behind Caddy, which forwards /atom/ to Atom."
        } else {
            ""
        },
        web = web.replace("PROJECT", project).replace("DEPLOY", deploy),
        without = if without.is_empty() {
            String::new()
        } else {
            format!(
                "\x20     # Left out on purpose: `{CLI} deploy --without`.\n\
                 \x20     ATOM_APP_WITHOUT: {}\n",
                without.join(",")
            )
        },
    )
}

const CADDYFILE: &str = "# The UI's files, and Atom under /atom/ without the prefix, as they are\n\
# served in development. For HTTPS, name the site's domain instead of :80, publish\n\
# 443 too, and set ATOM_AUTH_COOKIE_SECURE=true in .env.\n\
:80 {\n\
\tencode zstd gzip\n\
\thandle_path /atom/* {\n\
\t\treverse_proxy atom:8080\n\
\t}\n\
\thandle {\n\
\t\troot * /srv\n\
\t\ttry_files {path} /index.html\n\
\t\tfile_server\n\
\t}\n\
}\n";

fn dockerfile(s: &Settings, deploy: &str, out: &str) -> String {
    let install = s.install.trim();
    let install = if install.is_empty() {
        String::new()
    } else {
        format!("RUN {install}\n")
    };
    format!(
        "# The app's UI, built with the commands of ui/ui.toml and served by Caddy.\n\
         FROM {NODE} AS build\n\
         RUN corepack enable\n\
         WORKDIR /ui\n\
         COPY ui/ ./\n\
         {install}\
         RUN {build}\n\
         \n\
         FROM caddy:2-alpine\n\
         COPY {deploy}/Caddyfile /etc/caddy/Caddyfile\n\
         COPY --from=build /ui/{out} /srv\n",
        build = s.build.trim(),
    )
}

/// What the UI's build is given of the project: `ui/`, without what it
/// makes or installs, and the Caddyfile.
fn ignore(deploy: &str, out: &str) -> String {
    format!("*\n!ui/\nui/node_modules\nui/{out}\n!{deploy}/Caddyfile\n")
}

/// The deployment's own secrets, made here.
fn secrets() -> Result<String> {
    let random = |n: usize| -> Result<Vec<u8>> {
        let mut b = vec![0u8; n];
        getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(b)
    };
    let hex = |b: Vec<u8>| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let key = |b: Vec<u8>| base64::engine::general_purpose::STANDARD.encode(b);
    Ok(format!(
        "# The secrets of this deployment, made by `{CLI} deploy`. Keep this file\n\
         # out of git, and keep it: Atom's keys encrypt what it keeps.\n\
         POSTGRES_PASSWORD={}\n\
         # The admin's password the first time Atom starts.\n\
         ADMIN_SECRET={}\n\
         ATOM_KEY_ENCRYPTION_KEY={}\n\
         ATOM_PKI_CA_KEY_ENCRYPTION_KEY={}\n\
         # Behind HTTPS, have Atom's cookies sent only over it.\n\
         ATOM_AUTH_COOKIE_SECURE=false\n\
         WEB_PORT=8000\n",
        hex(random(24)?),
        hex(random(16)?),
        key(random(32)?),
        key(random(32)?),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of the example app, which has its migrations, in a folder of
    /// its own.
    fn example(name: &str) -> PathBuf {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/proton-app");
        let dir = std::env::temp_dir().join(format!("proton_deploy_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        copy(&from, &dir);
        dir
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let name = e.file_name();
            if name == "node_modules" || name == ".proton" || name == "deploy" {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &to.join(name));
            } else {
                std::fs::copy(e.path(), to.join(name)).unwrap();
            }
        }
    }

    fn read(dir: &Path, file: &str) -> String {
        std::fs::read_to_string(dir.join("deploy").join(file)).unwrap()
    }

    #[test]
    fn an_app_without_a_ui_is_atom_and_its_database() {
        let dir = example("api");
        let w = write(&dir, &dir.join("deploy"), "dist", &[]).unwrap();
        assert_eq!(w.wrote, ["compose.yml", ".gitignore", ".env"]);
        assert!(!w.ui);
        let compose = read(&dir, "compose.yml");
        assert!(compose.contains("- ..:/app/project:ro"), "{compose}");
        assert!(compose.contains("\"${ATOM_PORT:-8080}:8080\""), "{compose}");
        assert!(!compose.contains("web:"), "{compose}");
        assert!(compose.contains("    shm_size: 1gb\n"), "{compose}");
        assert_eq!(read(&dir, ".gitignore"), ".env\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_projects_own_services_come_from_its_file() {
        let dir = std::env::temp_dir();
        let here = dir.canonicalize().unwrap();
        let all = serde_json::json!({
            "services": { "atom": {}, "redis": { "image": "redis" }, "web": {} },
            "networks": { "default": { "name": "proton-shop_1_default" } },
            "secrets": { "key": { "name": "proton-shop_1_key", "file": here.join("conf/key") } },
            "volumes": {
                "data": { "name": "proton-shop_1_data" },
                "shared": { "name": "shared", "external": true },
            },
        });
        let own = own(&all, &dir, "..").unwrap();
        let text = compose("shop", "1a2b", "..", "deploy", false, &[], &own, "");
        let has = |part: &str| assert!(text.contains(part), "{part}\n{text}");
        let extends = "    extends:\n      file: ../compose.yaml\n      service: ";
        has(&format!("  atom:\n{extends}atom\n    image: "));
        has(&format!("  redis:\n{extends}redis\n"));
        has("  files:\n  data: {}\n  shared: {\"name\":\"shared\",\"external\":true}\n");
        has("\nsecrets:\n  key: {\"file\":\"../conf/key\"}\n");
        assert!(
            !text.contains("web:") && !text.contains("networks:"),
            "{text}"
        );

        let taken = serde_json::json!({ "volumes": { "files": {} } });
        assert!(super::own(&taken, &dir, "..").is_err());
    }

    #[test]
    fn the_secrets_are_made_once_for_this_deployment_alone() {
        let (a, b) = (example("a"), example("b"));
        write(&a, &a.join("deploy"), "dist", &[]).unwrap();
        write(&b, &b.join("deploy"), "dist", &[]).unwrap();
        let env = read(&a, ".env");
        assert_ne!(env, read(&b, ".env"));
        for key in ["ATOM_KEY_ENCRYPTION_KEY", "ATOM_PKI_CA_KEY_ENCRYPTION_KEY"] {
            let value = env
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{key}=")))
                .unwrap();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(value)
                .unwrap();
            assert_eq!(bytes.len(), 32, "{key}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(a.join("deploy/.env"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Written again, the files follow the project and the secrets stay.
        let compose = read(&a, "compose.yml");
        let again = write(&a, &a.join("deploy"), "dist", &[]).unwrap();
        assert_eq!(again.kept, [".env"]);
        assert_eq!(read(&a, ".env"), env);
        // Docker Compose starts Atom anew for another rule, and only then.
        assert_eq!(read(&a, "compose.yml"), compose);
        assert!(compose.contains(&format!("atom.app: \"{}\"", again.app)));
        let rules = a.join("schema/access.cedar");
        let said = std::fs::read_to_string(&rules).unwrap();
        std::fs::write(&rules, format!("{said}\n// Another.\n")).unwrap();
        let other = write(&a, &a.join("deploy"), "dist", &[]).unwrap();
        assert_ne!(other.app, again.app);
        assert_ne!(read(&a, "compose.yml"), compose);
        std::fs::remove_dir_all(&a).unwrap();
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn a_ui_is_built_by_its_own_commands_and_served_beside_atom() {
        let dir = example("ui");
        std::fs::create_dir_all(dir.join("ui")).unwrap();
        std::fs::write(dir.join("ui/package.json"), "{}").unwrap();
        let no_build = write(&dir, &dir.join("deploy"), "dist", &[]).unwrap_err();
        assert!(
            no_build.to_string().contains("no `build` command"),
            "{no_build}"
        );
        let ui = Settings {
            install: "npm ci".into(),
            build: "npm run build".into(),
            ..Settings::default()
        };
        ui.save(&dir).unwrap();
        for bad in ["", "../out", "/srv"] {
            assert!(write(&dir, &dir.join("deploy"), bad, &[]).is_err(), "{bad}");
        }
        let w = write(&dir, &dir.join("deploy"), "build", &[]).unwrap();
        assert!(w.ui);
        let compose = read(&dir, "compose.yml");
        assert!(
            compose.contains("context: ..\n      dockerfile: deploy/web.Dockerfile"),
            "{compose}"
        );
        assert!(
            compose.contains("\"127.0.0.1:${CONSOLE_PORT:-8080}:8080\""),
            "{compose}"
        );
        let docker = read(&dir, "web.Dockerfile");
        assert!(
            docker.contains("RUN npm ci\nRUN npm run build\n"),
            "{docker}"
        );
        assert!(
            docker.contains("COPY --from=build /ui/build /srv"),
            "{docker}"
        );
        assert!(docker.contains("COPY deploy/Caddyfile"), "{docker}");
        let ignored = read(&dir, "web.Dockerfile.dockerignore");
        assert_eq!(
            ignored,
            "*\n!ui/\nui/node_modules\nui/build\n!deploy/Caddyfile\n"
        );
        assert!(read(&dir, "Caddyfile").contains("handle_path /atom/*"));
        // A UI that is skipped is not deployed.
        std::fs::create_dir_all(dir.join(".proton")).unwrap();
        std::fs::write(dir.join(".proton/ui-skipped"), "").unwrap();
        assert!(!write(&dir, &dir.join("deploy"), "dist", &[]).unwrap().ui);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_change_left_to_review_is_not_deployed() {
        let dir = example("review");
        std::fs::write(
            dir.join("migrations/postgres/0099_left.sql"),
            "-- review: drop the old column once its data is moved\n-- ALTER TABLE x DROP COLUMN y;\n",
        )
        .unwrap();
        let refused = write(&dir, &dir.join("deploy"), "dist", &[]).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("0099_left.sql has a change left"),
            "{refused:#}"
        );
        assert!(!dir.join("deploy").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_deploys_only_what_atom_in_production_starts() {
        let dir = example("strict");
        // Optional parts are left out by name, and Atom is told.
        write(
            &dir,
            &dir.join("deploy"),
            "dist",
            &["files".into(), "pki".into()],
        )
        .unwrap();
        let compose = read(&dir, "compose.yml");
        assert!(
            compose.contains("ATOM_APP_WITHOUT: files,pki\n"),
            "{compose}"
        );
        let typo = write(&dir, &dir.join("deploy"), "dist", &["file".into()]).unwrap_err();
        assert!(typo.to_string().contains("`file`"), "{typo:#}");
        // Without what Atom's own APIs check, nothing is written.
        std::fs::remove_dir_all(dir.join("deploy")).unwrap();
        // The app's own sharing stays; Atom's own objects go.
        std::fs::remove_file(dir.join("schema/core.cedar")).unwrap();
        std::fs::write(
            dir.join("schema/core.cedarschema"),
            "action \"manage_access\" appliesTo { principal: [Human], resource: [Business, Booking] };\n",
        )
        .unwrap();
        let refused = write(&dir, &dir.join("deploy"), "dist", &[])
            .unwrap_err()
            .to_string();
        for says in [
            "would refuse",
            "Platform:create_tenant",
            "Marketplace:manage_members",
            "--without files,pki,check",
        ] {
            assert!(refused.contains(says), "{says}: {refused}");
        }
        assert!(!dir.join("deploy/compose.yml").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_deploys_only_operations_that_have_their_code() {
        let dir = example("operations");
        let append = |file: &str, text: &str| {
            let was = std::fs::read_to_string(dir.join(file)).unwrap();
            std::fs::write(dir.join(file), format!("{was}\n{text}\n")).unwrap();
        };
        append(
            "schema/app.cedarschema",
            "action \"settle\" appliesTo { principal: [Human], resource: [Booking] };",
        );
        append(
            "proton.toml",
            "[operations.\"Booking.settle\"]\nresult = \"Booking\"\nhandler = \"operations/settle.ts#settle\"",
        );
        let deploy = || write(&dir, &dir.join("deploy"), "dist", &[]);
        let refused = |why: &str| {
            let says = format!("{:#}", deploy().expect_err(why));
            assert!(says.contains("operations/settle.ts"), "{why}: {says}");
            assert!(!dir.join("deploy").exists(), "{why}");
        };
        refused("there is no such file");
        std::fs::create_dir_all(dir.join("operations")).unwrap();
        let script = |text: &str| std::fs::write(dir.join("operations/settle.ts"), text).unwrap();
        script("export const settle = async (");
        refused("it cannot be read");
        script("export const other = async ({ target }) => target");
        refused("it does not export it");
        script("export const settle = 42");
        refused("it is no function");
        script("export const settle = async ({ target }) => target");
        // A test that is wrong does not stop Atom.
        append("access.tests.toml", "[[nonsense");
        let line = "      ATOM_EVENTS_AMQP_URL: ${ATOM_EVENTS_AMQP_URL:?set it in .env}\n";
        assert_eq!(deploy().unwrap().events_for, None);
        assert!(!read(&dir, "compose.yml").contains("AMQP"));
        // One that needs events asks for where they go, until it is told.
        append("proton.toml", "requires_events = true");
        assert_eq!(
            deploy().unwrap().events_for.as_deref(),
            Some("Booking.settle")
        );
        assert!(read(&dir, "compose.yml").contains(line));
        append("deploy/.env", "ATOM_EVENTS_AMQP_URL=amqp://broker:5672");
        assert_eq!(deploy().unwrap().events_for, None);
        assert!(read(&dir, "compose.yml").contains(line));
        // Its settings: one that has to be set, and one that need not be.
        append(
            "proton.toml",
            "[settings]\nAPP_CURRENCY = \"String\"\nAPP_MOST = { type = \"Long\", default = 5 }",
        );
        assert_eq!(deploy().unwrap().unset, ["APP_CURRENCY"]);
        let text = read(&dir, "compose.yml");
        assert!(text.contains("      APP_CURRENCY: ${APP_CURRENCY:?set it in .env}\n"));
        assert!(text.contains("      APP_MOST: ${APP_MOST:-}\n"), "{text}");
        append("deploy/.env", "APP_CURRENCY=EUR");
        assert_eq!(deploy().unwrap().unset, [""; 0]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The project's own file says it for Atom, or leaves it to be said.
    #[test]
    fn a_project_says_itself_where_its_events_go() {
        let of = |is: Value| {
            let atom = serde_json::json!({ "environment": { EVENTS: is } });
            says(&serde_json::json!({ "services": { "atom": atom } }), EVENTS)
        };
        assert!(of("amqp://broker:5672".into()));
        assert!(!of(Value::Null));
        assert!(!of("".into()) && !of(" ".into()));
        assert!(!says(&Value::Null, EVENTS));
    }

    #[test]
    fn it_deploys_only_migrations_that_follow_the_model() {
        let dir = example("behind");
        let schema = dir.join("schema/app.cedarschema");
        let text = std::fs::read_to_string(&schema).unwrap();
        // One more model the migrations do not have yet.
        std::fs::write(&schema, format!("{text}\nentity Note in [Marketplace] {{ marketplace: Marketplace, text: String }};\n")).unwrap();
        let behind = write(&dir, &dir.join("deploy"), "dist", &[]).unwrap_err();
        assert!(
            behind.to_string().contains("behind the model"),
            "{behind:#}"
        );
        std::fs::remove_dir_all(dir.join("migrations/postgres")).unwrap();
        let none = write(&dir, &dir.join("deploy"), "dist", &[]).unwrap_err();
        assert!(
            none.to_string().contains("no PostgreSQL migrations"),
            "{none:#}"
        );
        assert!(!dir.join("deploy/compose.yml").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_and_ways_are_what_compose_takes() {
        assert_eq!(compose_name("My Shop.v2"), "my-shop-v2");
        assert_eq!(compose_name("_x"), "app-_x");
        assert_eq!(compose_name("--"), "app");
        let base = std::env::temp_dir().join(format!("proton_deploy_ways_{}", std::process::id()));
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        assert_eq!(relative(&base.join("a/b"), &base).unwrap(), "../..");
        assert_eq!(relative(&base, &base.join("a/b")).unwrap(), "a/b");
        assert_eq!(relative(&base, &base).unwrap(), ".");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
