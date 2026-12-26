//! D2 diagrams (```` ```d2 ```` blocks of the wiki's pages), drawn here since D2 in the browser is a download of 5 MB.
//! The official D2 library (Go) is in a small program of its own, `caley-d2` (`backend/d2/`), started once per drawing:
//! whoever writes a page writes its diagrams, and a text that made D2 crash, hang or fill the memory ends only that
//! program. It gets nothing but the text (no environment, no arguments) and is ended after `PATIENCE`.
//!
//! A signed-in user has any text drawn (the editor's preview does as they type). A visitor who is not signed in names a
//! public page, and only a diagram that stands in it is drawn, so nobody uses the server to draw their own.
//!
//! The page shows a drawing as an `<img>` (`frontend/src/lib/d2.ts`), where nothing in it runs or loads.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::ApiError;
use crate::oidc::{AppState, CurrentUser};

/// The longest text of one diagram.
const MAX_TEXT_BYTES: usize = 64 << 10;
/// The largest answer of the program (its own limit is 4 MiB of SVG, which JSON makes longer).
const MAX_ANSWER_BYTES: u64 = 16 << 20;
/// How long the program may take (it gives up by itself after 4 s).
const PATIENCE: Duration = Duration::from_secs(6);

/// The routes for signed-in users, relative to `/api`.
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(draw))
}

/// The route for visitors of public pages, relative to `/api`.
pub fn public_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(draw_public))
}

/// A diagram drawn, or what is wrong with its text: one of `svg` and `mistake`.
#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Drawing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// in D2's words (English)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mistake: Option<String>,
    /// the mistake's line, from 1; 0 when it is in no one line
    pub line: u32,
}

impl Drawing {
    fn mistake(text: &str) -> Self {
        Drawing {
            mistake: Some(text.to_owned()),
            ..Drawing::default()
        }
    }
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct DiagramText {
    /// the diagram, in D2
    pub text: String,
    /// drawn for a dark page
    #[serde(default)]
    pub dark: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct PublicDiagram {
    /// the public page it stands in
    pub page: String,
    /// the diagram's text, as the page has it
    pub text: String,
    /// drawn for a dark page
    #[serde(default)]
    pub dark: bool,
}

/// The program that draws, and how many may run at once.
pub struct Diagrams {
    program: PathBuf,
    patience: Duration,
    users: Semaphore,
    /// apart, so visitors never keep the users waiting
    visitors: Semaphore,
}

impl Diagrams {
    /// `program`: `D2_PATH`, else `caley-d2` beside this program.
    pub fn new(program: Option<PathBuf>) -> Self {
        let beside = || {
            std::env::current_exe()
                .unwrap_or_default()
                .with_file_name("caley-d2")
        };
        Diagrams {
            program: program.unwrap_or_else(beside),
            patience: PATIENCE,
            users: Semaphore::new(2),
            visitors: Semaphore::new(1),
        }
    }

    async fn draw(&self, asked: &DiagramText, turns: &Semaphore) -> anyhow::Result<Drawing> {
        let _turn = turns.acquire().await?;
        match tokio::time::timeout(self.patience, self.run(asked)).await {
            Ok(drawing) => drawing,
            Err(_) => Ok(Drawing::mistake("it takes too long to draw")),
        }
    }

    /// One run of the program. Dropped (the wait is over, the request gone), it ends the program too.
    async fn run(&self, asked: &DiagramText) -> anyhow::Result<Drawing> {
        let mut child = tokio::process::Command::new(&self.program)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| anyhow::anyhow!("{}: {e}", self.program.display()))?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            anyhow::bail!("no pipes");
        };
        // (a program that ended before it read everything says so by its status)
        let _ = stdin.write_all(&serde_json::to_vec(asked)?).await;
        drop(stdin);
        let mut answer = Vec::new();
        stdout
            .take(MAX_ANSWER_BYTES)
            .read_to_end(&mut answer)
            .await?;
        // ended by its own limits, or a crash: this text cannot be drawn
        if answer.len() as u64 == MAX_ANSWER_BYTES || !child.wait().await?.success() {
            return Ok(Drawing::mistake("it is too large to draw"));
        }
        Ok(serde_json::from_slice(&answer)?)
    }
}

type Answer = Result<Json<Drawing>, (StatusCode, Json<ApiError>)>;

fn refused(status: StatusCode, error: &str) -> (StatusCode, Json<ApiError>) {
    (status, Json(ApiError::new(error)))
}

async fn answer(state: &AppState, asked: &DiagramText, turns: &Semaphore) -> Answer {
    match state.diagrams.draw(asked, turns).await {
        Ok(drawing) => Ok(Json(drawing)),
        Err(e) => {
            eprintln!("[diagrams] not drawn: {e}");
            Err(refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable"))
        }
    }
}

/// Draws a D2 diagram.
#[utoipa::path(
    post,
    path = "/diagram",
    request_body = DiagramText,
    responses(
        (status = 200, body = Drawing),
        (status = 413, body = ApiError, description = "`too_large`: more than 64 KiB of text"),
        (status = 503, body = ApiError, description = "`unavailable`: the program that draws is missing or broken"),
    )
)]
async fn draw(
    State(state): State<AppState>,
    _user: CurrentUser,
    Json(asked): Json<DiagramText>,
) -> Answer {
    if asked.text.len() > MAX_TEXT_BYTES {
        return Err(refused(StatusCode::PAYLOAD_TOO_LARGE, "too_large"));
    }
    answer(&state, &asked, &state.diagrams.users).await
}

/// Draws a D2 diagram of a public wiki page, for anyone.
#[utoipa::path(
    post,
    path = "/public/diagram",
    request_body = PublicDiagram,
    responses(
        (status = 200, body = Drawing),
        (status = 404, body = ApiError, description = "`not_found`: no public page has this diagram"),
        (status = 413, body = ApiError, description = "`too_large`: more than 64 KiB of text"),
        (status = 503, body = ApiError, description = "`unavailable`: the program that draws is missing or broken"),
    )
)]
async fn draw_public(State(state): State<AppState>, Json(asked): Json<PublicDiagram>) -> Answer {
    if asked.text.len() > MAX_TEXT_BYTES {
        return Err(refused(StatusCode::PAYLOAD_TOO_LARGE, "too_large"));
    }
    if !crate::wiki::public_page_has_code(&state.wiki, &asked.page, "d2", &asked.text).await {
        return Err(refused(StatusCode::NOT_FOUND, "not_found"));
    }
    let PublicDiagram { text, dark, .. } = asked;
    answer(
        &state,
        &DiagramText { text, dark },
        &state.diagrams.visitors,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in for `caley-d2` (which has its own tests, `d2/main_test.go`): a shell script.
    fn stand_in(script: &str) -> Diagrams {
        let path = std::env::temp_dir().join(format!("caley-d2-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Diagrams {
            patience: Duration::from_millis(700),
            ..Diagrams::new(Some(path))
        }
    }

    async fn drawn(diagrams: &Diagrams, text: &str) -> anyhow::Result<Drawing> {
        let asked = DiagramText {
            text: text.into(),
            dark: false,
        };
        diagrams.draw(&asked, &diagrams.users).await
    }

    #[tokio::test]
    async fn the_program_gets_the_text_and_answers_the_drawing() {
        // (what it was sent, given back as the drawing)
        let echo =
            r#"text=$(/bin/cat | /bin/sed 's/"/\\"/g'); printf '{"svg":"%s","line":0}' "$text""#;
        let drawing = drawn(&stand_in(echo), "a -> b").await.unwrap();
        assert_eq!(
            drawing.svg.as_deref(),
            Some(r#"{"text":"a -> b","dark":false}"#)
        );
        assert_eq!((drawing.mistake, drawing.line), (None, 0));
    }

    /// Whatever becomes of the program, the answer says something and the next diagram is drawn.
    #[tokio::test]
    async fn a_program_that_fails_is_a_diagram_not_drawn() {
        let crashed = drawn(&stand_in("exit 3"), "a").await.unwrap();
        assert_eq!(crashed.mistake.as_deref(), Some("it is too large to draw"));
        let hangs = stand_in("exec /bin/sleep 30");
        let slow = drawn(&hangs, "a").await.unwrap();
        assert_eq!(slow.mistake.as_deref(), Some("it takes too long to draw"));
        assert_eq!(hangs.users.available_permits(), 2);
        assert!(drawn(&stand_in("echo nonsense"), "a").await.is_err());
        let none = Diagrams::new(Some("/nowhere/caley-d2".into()));
        assert!(drawn(&none, "a").await.is_err());
    }
}
