//! Who is in an encrypted wiki. hazel-cms keeps the members and their roles; a member also needs the wiki's key, which an
//! owner's browser encrypts to the OpenPGP key of the one it adds and signs. Whether that key is really theirs, and the
//! signature the owner's, the two browsers check by the keys their users trust, as with encrypted mail: what is answered
//! here about people's keys is only the server's word.
//!
//! Someone taken out keeps what they had, so the ones who stay get a new key in the same step, and nothing is written with
//! the old one any more (`guard`). A member who leaves cannot make that key for the others: the wiki is marked instead,
//! and an owner does.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::Query;
use hazel_cms::{SpaceError, SpaceRole};
use sqlx::SqlitePool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{MAX_KEYS, failed, is_encrypted, is_message, role_name};
use crate::api::{ApiError, StatusOk};
use crate::oidc::{AppState, CurrentUser};

/// Someone with their OpenPGP keys, as the server has them.
#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct WikiPerson {
    pub id: String,
    #[schema(required)]
    pub name: Option<String>,
    /// the address their identity provider has verified; null when it has none
    #[schema(required)]
    pub email: Option<String>,
    /// their own public keys, armored, those whose private half is in their vault; none: no wiki can be encrypted to them
    pub keys: Vec<String>,
}

/// A member, for the owner who makes a new key.
#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct WikiMember {
    #[serde(flatten)]
    pub person: WikiPerson,
    /// `owner`, `editor` or `viewer`
    pub role: String,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct WikiMembers {
    /// the number of the wiki's key now
    pub generation: i64,
    pub people: Vec<WikiMember>,
}

pub(super) async fn person(db: &SqlitePool, id: &str) -> sqlx::Result<WikiPerson> {
    let known: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT display_name, verified_email FROM user_settings WHERE user_id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?;
    let (name, email) = known.unwrap_or_default();
    let keys = sqlx::query_scalar(
        "SELECT p.armored FROM pgp_public_keys p JOIN pgp_private_keys v
           ON v.user_id = p.user_id AND upper(v.fingerprint) = upper(p.fingerprint)
          WHERE p.user_id = ? AND p.is_own = 1 ORDER BY p.created_at, p.fingerprint",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    Ok(WikiPerson {
        id: id.to_owned(),
        name,
        email,
        keys,
    })
}

fn refused(status: StatusCode, code: &str) -> Response {
    (status, Json(ApiError::new(code))).into_response()
}

/// The answer for whoever is no owner of an encrypted wiki `space`: to one who is not in it, there is none.
async fn not_owner(state: &AppState, user: &str, space: &str) -> Option<Response> {
    let of = async {
        let spaces = state.wiki.spaces_of(user).await?;
        let role = spaces.into_iter().find(|(s, _)| s.id == space);
        anyhow::Ok(role.map(|(_, role)| role))
    };
    match (of.await, is_encrypted(&state.db, space).await) {
        (Ok(Some(role)), Ok(true)) => {
            (!matches!(role, SpaceRole::Owner)).then(|| refused(StatusCode::FORBIDDEN, "not_owner"))
        }
        (Ok(_), Ok(_)) => Some(refused(StatusCode::NOT_FOUND, "not found")),
        (Err(e), _) => Some(failed("the members of an encrypted wiki", e)),
        (_, Err(e)) => Some(failed("the members of an encrypted wiki", e)),
    }
}

/// What hazel-cms refuses, by the codes its own routes give.
fn space_error(e: SpaceError) -> Response {
    match e {
        SpaceError::LastOwner => refused(StatusCode::CONFLICT, "last_owner"),
        SpaceError::NoSpace | SpaceError::NotMember => refused(StatusCode::NOT_FOUND, "not found"),
        e => failed("the members of an encrypted wiki", e),
    }
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PersonQuery {
    pub space: String,
    /// the address the person signs in with
    pub email: String,
}

/// Someone to add to an encrypted wiki, by the address their identity provider has verified: for the wiki's owners.
#[utoipa::path(
    get,
    path = "/wiki/encrypted/person",
    params(PersonQuery),
    responses(
        (status = 200, body = WikiPerson),
        (status = 403, body = ApiError, description = "`not_owner`"),
        (status = 404, body = ApiError, description = "`person_not_found`, or no encrypted wiki of the user's"),
        (status = 409, body = ApiError, description = "`already_member`: the user's own address"),
        (status = 500, body = ApiError)
    )
)]
pub async fn find_person(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<PersonQuery>,
) -> Response {
    if let Some(refusal) = not_owner(&state, &user.user_id, &q.space).await {
        return refusal;
    }
    let found = async {
        match crate::db::user_by_verified_email(&state.db, &q.email).await? {
            // (they need no key from themselves)
            Some((id, _)) if id == user.user_id => {
                return Ok(Err(refused(StatusCode::CONFLICT, "already_member")));
            }
            Some((id, _)) => anyhow::Ok(Ok(Some(person(&state.db, &id).await?))),
            None => Ok(Ok(None)),
        }
    };
    match found.await {
        Ok(Err(refusal)) => refusal,
        Ok(Ok(Some(person))) => Json(person).into_response(),
        Ok(Ok(None)) => refused(StatusCode::NOT_FOUND, "person_not_found"),
        Err(e) => failed("someone to add to an encrypted wiki", e),
    }
}

#[derive(serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SpaceQuery {
    pub space: String,
}

/// The members of an encrypted wiki with their keys, for an owner who makes a new key.
#[utoipa::path(
    get,
    path = "/wiki/encrypted/members",
    params(SpaceQuery),
    responses(
        (status = 200, body = WikiMembers),
        (status = 403, body = ApiError, description = "`not_owner`"),
        (status = 404, body = ApiError, description = "no encrypted wiki of the user's"),
        (status = 500, body = ApiError)
    )
)]
pub async fn list_members(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<SpaceQuery>,
) -> Response {
    if let Some(refusal) = not_owner(&state, &user.user_id, &q.space).await {
        return refusal;
    }
    let members = async {
        let generation =
            sqlx::query_scalar("SELECT generation FROM encrypted_wikis WHERE space = ?")
                .bind(&q.space)
                .fetch_one(&state.db)
                .await?;
        let mut people = Vec::new();
        for member in state.wiki.space_members(&q.space).await? {
            let mut person = person(&state.db, &member.user_id).await?;
            person.name = person.name.or(member.name);
            people.push(WikiMember {
                role: role_name(&member.role),
                person,
            });
        }
        anyhow::Ok(WikiMembers { generation, people })
    };
    match members.await {
        Ok(members) => Json(members).into_response(),
        Err(e) => failed("the members of an encrypted wiki", e),
    }
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct NewWikiMember {
    pub space: String,
    /// their id (`GET /wiki/encrypted/person`)
    pub user: String,
    /// the address they were found by, which must still be theirs
    pub email: String,
    /// `owner`, `editor` or `viewer`; someone who is in the wiki keeps the role they have
    pub role: String,
    /// the wiki's key as an armored OpenPGP message to the person's key, signed by the user
    pub key: String,
    /// the number of the key in it
    pub generation: i64,
}

/// Adds someone to an encrypted wiki and leaves them its key; someone who is in it already gets the key again.
#[utoipa::path(
    post,
    path = "/wiki/encrypted/member",
    request_body = NewWikiMember,
    responses(
        (status = 200, body = StatusOk),
        (status = 400, body = ApiError, description = "no such role, or not an OpenPGP message"),
        (status = 403, body = ApiError, description = "`not_owner`"),
        (status = 404, body = ApiError, description = "`person_not_found`, or no encrypted wiki of the user's"),
        (status = 409, body = ApiError, description = "`wiki_key_changed`: another owner has made a new key"),
        (status = 500, body = ApiError)
    )
)]
pub async fn add_member(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<NewWikiMember>,
) -> Response {
    let role = match body.role.as_str() {
        "owner" => SpaceRole::Owner,
        "editor" => SpaceRole::Editor,
        "viewer" => SpaceRole::Viewer,
        _ => return refused(StatusCode::BAD_REQUEST, "invalid role"),
    };
    if !is_message(&body.key) || body.user == user.user_id {
        return refused(StatusCode::BAD_REQUEST, "invalid key");
    }
    if let Some(refusal) = not_owner(&state, &user.user_id, &body.space).await {
        return refusal;
    }
    let person = match crate::db::user_by_verified_email(&state.db, &body.email).await {
        Ok(Some(person)) if person.0 == body.user => person,
        Ok(_) => return refused(StatusCode::NOT_FOUND, "person_not_found"),
        Err(e) => return failed("a new member of an encrypted wiki", e),
    };
    let added = async {
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        if !is_generation(&mut tx, &body.space, body.generation).await? {
            return Ok(Some(refused(StatusCode::CONFLICT, "wiki_key_changed")));
        }
        offer(
            &mut tx,
            &body.space,
            &body.user,
            &user.user_id,
            body.generation,
            &body.key,
        )
        .await?;
        let member = state.wiki.add_space_member(
            &body.space,
            &person.0,
            person.1.as_deref(),
            role,
            &user.user_id,
        );
        match member.await {
            Ok(_) | Err(SpaceError::AlreadyMember) => {}
            Err(e) => return Ok(Some(space_error(e))),
        }
        tx.commit().await?;
        anyhow::Ok(None)
    };
    match added.await {
        Ok(None) => Json(StatusOk::OK).into_response(),
        Ok(Some(refusal)) => refusal,
        Err(e) => failed("a new member of an encrypted wiki", e),
    }
}

async fn is_generation(
    tx: &mut sqlx::SqliteConnection,
    space: &str,
    generation: i64,
) -> sqlx::Result<bool> {
    let now: Option<i64> =
        sqlx::query_scalar("SELECT generation FROM encrypted_wikis WHERE space = ?")
            .bind(space)
            .fetch_optional(tx)
            .await?;
    Ok(now == Some(generation))
}

async fn offer(
    tx: &mut sqlx::SqliteConnection,
    space: &str,
    to: &str,
    from: &str,
    generation: i64,
    message: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO encrypted_wiki_offers (space, user_id, from_user, generation, message) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (space, user_id) DO UPDATE
            SET from_user = excluded.from_user, generation = excluded.generation, message = excluded.message",
    )
    .bind(space)
    .bind(to)
    .bind(from)
    .bind(generation)
    .bind(message)
    .execute(tx)
    .await?;
    Ok(())
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct MemberKey {
    pub user: String,
    /// an armored OpenPGP message to that member's key, signed by the user; the user's own as `PUT /wiki/encrypted/keys`
    /// takes it
    pub key: String,
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct RenewedWikiKey {
    pub space: String,
    /// the number of the key it replaces
    pub generation: i64,
    /// a member who is taken out in the same step
    #[serde(default)]
    pub remove: Option<String>,
    /// the new key for the user and every member who stays and has an OpenPGP key
    pub keys: Vec<MemberKey>,
}

/// Gives an encrypted wiki a new key, and takes a member out with it. Both happen or neither: without the new key, the
/// one taken out could read on what the server stores.
#[utoipa::path(
    post,
    path = "/wiki/encrypted/renew",
    request_body = RenewedWikiKey,
    responses(
        (status = 200, body = StatusOk),
        (status = 400, body = ApiError, description = "not OpenPGP messages, or none for the user"),
        (status = 403, body = ApiError, description = "`not_owner`"),
        (status = 404, body = ApiError, description = "no encrypted wiki of the user's, or nobody of that id in it"),
        (status = 409, body = ApiError, description = "`wiki_key_changed`: another owner was faster, or the members are others now"),
        (status = 500, body = ApiError)
    )
)]
pub async fn renew(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<RenewedWikiKey>,
) -> Response {
    let me = &user.user_id;
    let gone = body.remove.as_deref();
    if body.keys.len() > MAX_KEYS
        || !body.keys.iter().all(|k| is_message(&k.key))
        || !body.keys.iter().any(|k| &k.user == me)
        || gone == Some(me)
    {
        return refused(StatusCode::BAD_REQUEST, "invalid key");
    }
    if let Some(refusal) = not_owner(&state, me, &body.space).await {
        return refusal;
    }
    let renewed = async {
        let mut stays = Vec::new();
        let mut found = gone.is_none();
        for member in state.wiki.space_members(&body.space).await? {
            if gone == Some(member.user_id.as_str()) {
                found = true;
            } else {
                stays.push(person(&state.db, &member.user_id).await?);
            }
        }
        if !found {
            return Ok(Some(refused(StatusCode::NOT_FOUND, "not found")));
        }
        let given = |id: &str| body.keys.iter().any(|k| k.user == id);
        let changed = body
            .keys
            .iter()
            .any(|k| stays.iter().all(|p| p.id != k.user))
            || stays.iter().any(|p| !p.keys.is_empty() && !given(&p.id));

        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        if changed || !is_generation(&mut tx, &body.space, body.generation).await? {
            return Ok(Some(refused(StatusCode::CONFLICT, "wiki_key_changed")));
        }
        let generation = body.generation + 1;
        sqlx::query("UPDATE encrypted_wikis SET generation = ?, renew = 0 WHERE space = ?")
            .bind(generation)
            .bind(&body.space)
            .execute(&mut *tx)
            .await?;
        for forget in [
            "DELETE FROM encrypted_wiki_keys WHERE space = ? AND user_id = ?",
            "DELETE FROM encrypted_wiki_offers WHERE space = ? AND user_id = ?",
        ] {
            sqlx::query(forget)
                .bind(&body.space)
                .bind(gone)
                .execute(&mut *tx)
                .await?;
        }
        for key in &body.keys {
            if &key.user == me {
                super::keep(&mut tx, &body.space, me, generation, &key.key).await?;
            } else {
                offer(&mut tx, &body.space, &key.user, me, generation, &key.key).await?;
            }
        }
        if let Some(gone) = gone
            && let Err(e) = state.wiki.remove_space_member(&body.space, gone, me).await
        {
            return Ok(Some(space_error(e)));
        }
        tx.commit().await?;
        anyhow::Ok(None)
    };
    match renewed.await {
        Ok(None) => {
            state.sealed_live.key_changed(&body.space).await;
            Json(StatusOk::OK).into_response()
        }
        Ok(Some(refusal)) => refusal,
        Err(e) => failed("a new key for an encrypted wiki", e),
    }
}

/// The user leaves an encrypted wiki; an owner is then told to make a new key.
#[utoipa::path(
    delete,
    path = "/wiki/encrypted/member",
    params(SpaceQuery),
    responses(
        (status = 200, body = StatusOk),
        (status = 404, body = ApiError, description = "no encrypted wiki of the user's"),
        (status = 409, body = ApiError, description = "`last_owner`"),
        (status = 500, body = ApiError)
    )
)]
pub async fn leave(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<SpaceQuery>,
) -> Response {
    let me = &user.user_id;
    match is_encrypted(&state.db, &q.space).await {
        Ok(true) => {}
        Ok(false) => return refused(StatusCode::NOT_FOUND, "not found"),
        Err(e) => return failed("leaving an encrypted wiki", e),
    }
    if let Err(e) = state.wiki.remove_space_member(&q.space, me, me).await {
        return space_error(e);
    }
    state.sealed_live.members_changed(&q.space).await;
    match left(&state.db, me, Some(&q.space)).await {
        Ok(()) => Json(StatusOk::OK).into_response(),
        Err(e) => failed("leaving an encrypted wiki", e),
    }
}

/// Marks the encrypted wikis `user` has just left (all of them, or `space`) as in need of a new key, and forgets theirs.
pub async fn left(db: &SqlitePool, user: &str, space: Option<&str>) -> sqlx::Result<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE encrypted_wikis SET renew = 1 WHERE (?2 IS NULL OR space = ?2) AND space IN (
            SELECT space FROM encrypted_wiki_keys WHERE user_id = ?1
            UNION SELECT space FROM encrypted_wiki_offers WHERE user_id = ?1)",
    )
    .bind(user)
    .bind(space)
    .execute(&mut *tx)
    .await?;
    for forget in [
        "DELETE FROM encrypted_wiki_keys WHERE user_id = ?1 AND (?2 IS NULL OR space = ?2)",
        "DELETE FROM encrypted_wiki_offers WHERE user_id = ?1 AND (?2 IS NULL OR space = ?2)",
    ] {
        sqlx::query(forget)
            .bind(user)
            .bind(space)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

pub(super) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(find_person))
        .routes(routes!(list_members))
        .routes(routes!(add_member, leave))
        .routes(routes!(renew))
}
