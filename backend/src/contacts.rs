use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use base64::prelude::*;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use crate::caldav::{CalDavClient, Precondition, is_precondition_failed};
use crate::carddav::{self, AddressEntry, ContactValues, TypedEntry, contact_href};
use crate::db;
use crate::oidc::{AppState, CurrentUser};
use crate::sse::SseMessage;

/// A cached CardDAV address book.
#[derive(Serialize, Clone, ToSchema)]
pub struct AddressbookJson {
    pub account_id: String,
    pub href: String,
    pub name: String,
}

/// A cached contact.
#[derive(Serialize, Clone, ToSchema)]
pub struct ContactJson {
    pub account_id: String,
    pub uid: String,
    pub addressbook_href: String,
    pub fn_name: String,
    pub emails: Vec<TypedEntry>,
    pub phones: Vec<TypedEntry>,
    pub addresses: Vec<AddressEntry>,
    pub org: String,
    /// a company, not a person (`X-ABShowAs:COMPANY` or `KIND:org` in its vCard); the people whose `org` is its name
    /// belong to it
    pub company: bool,
    pub has_photo: bool,
    /// Version of the photo (a hash of it), sent as `v` with the photo URL so the browser may keep the photo
    /// until it changes. None when there is no photo GET /api/contact/photo would serve.
    #[schema(required)]
    pub photo_rev: Option<String>,
}

/// Whether GET /api/contact/photo serves this photo: only embedded raster images (`data:image/…`, not SVG).
fn servable_photo(photo: &str) -> bool {
    photo
        .strip_prefix("data:")
        .and_then(|rest| rest.split([';', ',']).next())
        .map(|mime| {
            let mime = mime.to_ascii_lowercase();
            mime.starts_with("image/") && !mime.contains("svg")
        })
        .unwrap_or(false)
}

/// The photo's version: the first 16 hex digits of its SHA-256, when it is served at all.
pub(crate) fn photo_rev(photo: Option<&str>) -> Option<String> {
    use sha2::{Digest, Sha256};
    let photo = photo.filter(|p| servable_photo(p))?;
    let digest = Sha256::digest(photo.as_bytes());
    Some(digest.iter().take(8).map(|b| format!("{b:02x}")).collect())
}

/// All address books and contacts of the user.
#[derive(Serialize, ToSchema)]
pub struct ContactsResponse {
    pub addressbooks: Vec<AddressbookJson>,
    pub contacts: Vec<ContactJson>,
}

fn parse_typed_entries(json: &str) -> Vec<TypedEntry> {
    serde_json::from_str::<Vec<TypedEntry>>(json).unwrap_or_else(|_| {
        serde_json::from_str::<Vec<String>>(json)
            .unwrap_or_default()
            .into_iter()
            .map(|v| TypedEntry {
                value: v,
                type_label: "other".into(),
            })
            .collect()
    })
}

pub fn cached_to_json_pub(c: &db::CachedContact) -> ContactJson {
    cached_to_json(c)
}

fn cached_to_json(c: &db::CachedContact) -> ContactJson {
    let emails = parse_typed_entries(&c.emails);
    let phones = parse_typed_entries(&c.phones);
    let addresses: Vec<AddressEntry> = serde_json::from_str(&c.addresses).unwrap_or_default();
    ContactJson {
        account_id: c.account_id.clone(),
        uid: c.uid.clone(),
        addressbook_href: c.addressbook_href.clone(),
        fn_name: c.fn_name.clone(),
        emails,
        phones,
        addresses,
        org: c.org.clone(),
        company: c.company,
        has_photo: c.photo.as_deref().is_some_and(servable_photo),
        photo_rev: photo_rev(c.photo.as_deref()),
    }
}

/// A contact of the list: as `cached_to_json`, the photo known by its stored version.
fn list_row_to_json(c: db::ContactListRow) -> ContactJson {
    let addresses: Vec<AddressEntry> = serde_json::from_str(&c.addresses).unwrap_or_default();
    let photo_rev = Some(c.photo_rev).filter(|rev| !rev.is_empty());
    ContactJson {
        emails: parse_typed_entries(&c.emails),
        phones: parse_typed_entries(&c.phones),
        addresses,
        account_id: c.account_id,
        uid: c.uid,
        addressbook_href: c.addressbook_href,
        fn_name: c.fn_name,
        org: c.org,
        company: c.company,
        has_photo: photo_rev.is_some(),
        photo_rev,
    }
}

use crate::calendar::require_account_client;

/// All address books and their contacts (from the cache).
#[utoipa::path(
    get,
    path = "/contacts",
    responses(
        (status = 200, body = ContactsResponse),
        (status = 500, description = "database error (plain text)")
    )
)]
pub async fn list_contacts(State(state): State<AppState>, user: CurrentUser) -> impl IntoResponse {
    let addressbooks = match db::get_cached_addressbooks(&state.db, &user.user_id).await {
        Ok(a) => a,
        Err(e) => {
            eprintln!("[contacts] get_cached_addressbooks error: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response();
        }
    };
    let contacts = match db::get_contacts(&state.db, &user.user_id).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[contacts] get_contacts error: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response();
        }
    };

    let resp = ContactsResponse {
        addressbooks: addressbooks
            .into_iter()
            .map(|a| AddressbookJson {
                account_id: a.account_id,
                href: a.href,
                name: a.name,
            })
            .collect(),
        contacts: contacts.into_iter().map(list_row_to_json).collect(),
    };
    Json(resp).into_response()
}

/// A contact to create (no `uid`) or update.
#[derive(Deserialize, ToSchema)]
pub struct SaveContactRequest {
    /// the contact to update; none creates one
    pub uid: Option<String>,
    pub account_id: String,
    pub addressbook_href: String,
    #[serde(flatten)]
    pub values: ContactValues,
    /// for an update: the values the form was opened with. Only what differs from them is changed, so what
    /// changed elsewhere since stays; without them, what differs from the cached contact.
    pub base: Option<ContactValues>,
}

/// PUTs the card at `href` (`stored`: as cached, with its ETag) with the changes from `from` to `to`, `If-Match`
/// its ETag. Without one `If-Match` can take, or when the card changed on the server since (412), it is read again and the changes
/// made to the fresh card; a second 412 is the error. The card written and its new ETag (when the server said
/// it).
async fn put_changes(
    client: &CalDavClient,
    href: &str,
    uid: &str,
    stored: (String, String),
    from: &ContactValues,
    to: &ContactValues,
) -> anyhow::Result<(String, Option<String>)> {
    let (raw, etag) = stored;
    let condition = Precondition::matching(Some(&etag));
    if client.demo_mode || condition != Precondition::Any {
        let card = carddav::edit_vcard(&raw, uid, from, to);
        match carddav::put_contact(client, href, &card, condition).await {
            Err(e) if is_precondition_failed(&e) => {}
            result => return Ok((card, result?)),
        }
    }
    let (raw, etag) = client.get_event_tagged(href).await?;
    let card = carddav::edit_vcard(&raw, uid, from, to);
    let condition = Precondition::matching(etag.as_deref());
    let etag = carddav::put_contact(client, href, &card, condition).await?;
    Ok((card, etag))
}

/// Creates (no `uid`) or updates a contact on the CardDAV server and in the cache; sends
/// `contact_updated`. An update rewrites only the lines of the vCard whose values changed.
#[utoipa::path(
    post,
    path = "/contact",
    request_body = SaveContactRequest,
    responses(
        (status = 200, body = ContactJson, description = "the saved contact"),
        (status = 404, description = "no such CalDAV account or contact (plain text)"),
        (status = 409, description = "it kept changing on the server meanwhile (plain text)"),
        (status = 500, description = "database or configuration error (plain text)"),
        (status = 502, description = "the CardDAV server did not save it (plain text)")
    )
)]
pub async fn save_contact(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(req): Json<SaveContactRequest>,
) -> impl IntoResponse {
    let (account, client) = match require_account_client(&state, &user, &req.account_id).await {
        Ok(c) => c,
        Err(r) => return r,
    };

    let to = &req.values;
    let (uid, href, saved) = if let Some(uid) = req.uid.clone() {
        let stored =
            match db::get_contact(&state.db, account.id(), &req.addressbook_href, &uid).await {
                Ok(Some(c)) => c,
                Ok(None) => return (StatusCode::NOT_FOUND, "Contact not found").into_response(),
                Err(e) => {
                    eprintln!("[contacts] get_contact error: {e}");
                    return (StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response();
                }
            };
        let from = req.base.unwrap_or_else(|| ContactValues {
            fn_name: stored.fn_name,
            emails: parse_typed_entries(&stored.emails),
            phones: parse_typed_entries(&stored.phones),
            addresses: serde_json::from_str(&stored.addresses).unwrap_or_default(),
            org: stored.org,
            company: stored.company,
        });
        let href = stored
            .href
            .unwrap_or_else(|| contact_href(&req.addressbook_href, &uid));
        let stored = (stored.raw_vcard, stored.etag);
        let saved = put_changes(&client, &href, &uid, stored, &from, to).await;
        (uid, href, saved)
    } else {
        let uid = Uuid::new_v4().to_string();
        let href = contact_href(&req.addressbook_href, &uid);
        let card = carddav::build_vcard(&uid, to);
        let saved = carddav::put_contact(&client, &href, &card, Precondition::New).await;
        (uid, href, saved.map(|etag| (card, etag)))
    };
    let (raw_vcard, new_etag) = match saved {
        Ok(saved) => saved,
        Err(e) => {
            eprintln!("[contacts] put_contact error: {e}");
            let status = match is_precondition_failed(&e) {
                true => StatusCode::CONFLICT,
                false => StatusCode::BAD_GATEWAY,
            };
            return (status, "Failed to save contact on server").into_response();
        }
    };

    // Update local cache, from the card written: it may hold changes made elsewhere too
    let fields = carddav::parse_vcard(&raw_vcard);
    let values = fields.values;
    let emails_json = serde_json::to_string(&values.emails).unwrap_or_else(|_| "[]".to_string());
    let phones_json = serde_json::to_string(&values.phones).unwrap_or_else(|_| "[]".to_string());
    let addresses_json =
        serde_json::to_string(&values.addresses).unwrap_or_else(|_| "[]".to_string());
    let cache_etag = new_etag.unwrap_or_default();
    if let Err(e) = db::upsert_contact(
        &state.db,
        account.id(),
        &req.addressbook_href,
        &uid,
        &cache_etag,
        &href,
        &raw_vcard,
        &values.fn_name,
        &emails_json,
        &phones_json,
        &addresses_json,
        &values.org,
        values.company,
        fields.photo.as_deref(),
    )
    .await
    {
        eprintln!("[contacts] upsert_contact error: {e}");
    }

    let contact_json = ContactJson {
        account_id: req.account_id.clone(),
        uid: uid.clone(),
        addressbook_href: req.addressbook_href.clone(),
        fn_name: values.fn_name,
        emails: values.emails,
        phones: values.phones,
        addresses: values.addresses,
        org: values.org,
        company: values.company,
        has_photo: fields.photo.as_deref().is_some_and(servable_photo),
        photo_rev: photo_rev(fields.photo.as_deref()),
    };
    let contact_json_str = serde_json::to_string(&contact_json).ok();

    state.sse_broadcaster.send(
        &user.user_id,
        SseMessage::ContactUpdated {
            account_id: req.account_id,
            uid,
            addressbook_href: req.addressbook_href,
            contact_json: contact_json_str,
        },
    );

    Json(contact_json).into_response()
}

/// The contact to delete.
#[derive(Deserialize, ToSchema)]
pub struct DeleteContactRequest {
    pub account_id: String,
    pub uid: String,
    pub addressbook_href: String,
}

/// Deletes a contact on the CardDAV server and from the cache; sends `contact_removed`.
#[utoipa::path(
    delete,
    path = "/contact",
    request_body = DeleteContactRequest,
    responses(
        (status = 204, description = "deleted"),
        (status = 404, description = "no such CalDAV account or contact (plain text)"),
        (status = 500, description = "database or configuration error (plain text)"),
        (status = 502, description = "the CardDAV server did not delete it (plain text)")
    )
)]
pub async fn delete_contact(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(req): Json<DeleteContactRequest>,
) -> impl IntoResponse {
    let (account, client) = match require_account_client(&state, &user, &req.account_id).await {
        Ok(c) => c,
        Err(r) => return r,
    };

    let stored =
        match db::get_contact(&state.db, account.id(), &req.addressbook_href, &req.uid).await {
            Ok(Some(c)) => c,
            Ok(None) => return (StatusCode::NOT_FOUND, "Contact not found").into_response(),
            Err(e) => {
                eprintln!("[contacts] get_contact error: {e}");
                return (StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response();
            }
        };

    let href = stored
        .href
        .unwrap_or_else(|| contact_href(&req.addressbook_href, &req.uid));

    if let Err(e) = carddav::delete_contact(&client, &href).await {
        eprintln!("[contacts] delete_contact error: {e}");
        return (
            StatusCode::BAD_GATEWAY,
            "Failed to delete contact on server",
        )
            .into_response();
    }

    if let Err(e) =
        db::delete_contact_from_cache(&state.db, account.id(), &req.addressbook_href, &req.uid)
            .await
    {
        eprintln!("[contacts] delete_contact_from_cache error: {e}");
    }

    state.sse_broadcaster.send(
        &user.user_id,
        SseMessage::ContactRemoved {
            account_id: req.account_id,
            uid: req.uid,
            addressbook_href: req.addressbook_href,
        },
    );

    StatusCode::NO_CONTENT.into_response()
}

/// A contact, for its photo or vCard.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PhotoQuery {
    pub account_id: String,
    pub uid: String,
    pub addressbook_href: String,
    /// The photo's version (ContactJson.photo_rev): with it the response may be kept for good
    /// (photo only; ignored by the vCard).
    pub v: Option<String>,
}

/// The contact's embedded photo, if its bytes are a PNG, JPEG, GIF, WebP or AVIF: served as that type
/// (never SVG, the declared type or a remote URL). With `v` the current version it is cached for good,
/// else revalidated by `ETag` (`If-None-Match` → 304).
#[utoipa::path(
    get,
    path = "/contact/photo",
    params(PhotoQuery),
    responses(
        (status = 200, body = crate::api::Binary, content_type = "image/*", description = "the photo, as the image type its bytes are"),
        (status = 304, description = "unchanged (`If-None-Match`)"),
        (status = 404, description = "no such contact, or no photo served")
    )
)]
pub async fn get_contact_photo(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<PhotoQuery>,
    headers: HeaderMap,
) -> Response {
    let Ok(account) = crate::calendar::owned_account(&state, &user.user_id, &q.account_id).await
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let contact = match db::get_contact(&state.db, account.id(), &q.addressbook_href, &q.uid).await
    {
        Ok(Some(c)) => c,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };

    let photo = match contact.photo {
        Some(p) => p,
        None => return StatusCode::NOT_FOUND.into_response(),
    };

    // Remote photo URLs are not redirected to: that would be an open redirect, and
    // auto-loading them leaks the user's IP to an arbitrary host chosen by the
    // (untrusted) contact data. Only embedded data: photos are served.
    if photo.starts_with("http://") || photo.starts_with("https://") {
        return StatusCode::NOT_FOUND.into_response();
    }

    if let Some((image, bytes)) = photo_image(&photo) {
        {
            // The URL names the version (`v` = photo_rev): a changed photo gets another URL, so the
            // browser keeps this one. Without it (or with an old one), revalidate by ETag.
            let rev = photo_rev(Some(&photo)).unwrap_or_default();
            let etag = format!("\"{rev}\"");
            let cache = if q.v.as_deref() == Some(rev.as_str()) {
                "private, max-age=31536000, immutable"
            } else {
                "private, no-cache"
            };
            let fresh = headers
                .get(header::IF_NONE_MATCH)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.split(',').any(|t| t.trim() == etag));
            let common = [
                (header::CACHE_CONTROL, cache.to_string()),
                (header::ETAG, etag),
                (
                    header::HeaderName::from_static("x-content-type-options"),
                    "nosniff".to_string(),
                ),
            ];
            if fresh {
                return (StatusCode::NOT_MODIFIED, common).into_response();
            }
            return (
                common,
                [(header::CONTENT_TYPE, image.content_type())],
                bytes,
            )
                .into_response();
        }
    }

    StatusCode::NOT_FOUND.into_response()
}

/// An embedded photo (`data:<mime>;base64,<data>`) and the image type its bytes are. The mime is the
/// vCard's (untrusted): only bytes that are a raster image are served, so nothing active renders same-origin.
fn photo_image(photo: &str) -> Option<(crate::raster_image::AllowedImage, Vec<u8>)> {
    let (_, b64) = photo.strip_prefix("data:")?.split_once(',')?;
    let bytes = BASE64_STANDARD.decode(b64.trim()).ok()?;
    Some((crate::raster_image::detect_allowed_image(&bytes)?, bytes))
}

/// The contact's vCard as stored on the server.
#[utoipa::path(
    get,
    path = "/contact/vcf",
    params(PhotoQuery),
    responses(
        (status = 200, body = String, content_type = "text/vcard", description = "the vCard"),
        (status = 404, description = "no such contact")
    )
)]
pub async fn get_contact_vcf(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(q): Query<PhotoQuery>,
) -> Response {
    let Ok(account) = crate::calendar::owned_account(&state, &user.user_id, &q.account_id).await
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let contact = match db::get_contact(&state.db, account.id(), &q.addressbook_href, &q.uid).await
    {
        Ok(Some(c)) => c,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [(header::CONTENT_TYPE, "text/vcard; charset=utf-8")],
        contact.raw_vcard,
    )
        .into_response()
}

/// How many contacts one request may ask the notes of.
const MAX_CONTACTS: usize = 200;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ContactPagesQuery {
    /// the UIDs of the contacts (a company's and its people's), at most 200
    #[serde(default)]
    pub uid: Vec<String>,
}

/// The pages of the user's wikis that link to one of the contacts, each once, the last changed first: the notes about
/// them. A link names the contact by its UID, so the caller needs no such contact.
#[utoipa::path(
    get,
    path = "/contact/pages",
    params(ContactPagesQuery),
    responses(
        (status = 200, body = Vec<crate::wiki::LinkingPage>),
        (status = 400, body = crate::api::ApiError, description = "more than 200 contacts"),
        (status = 500, description = "the wiki could not be read (plain text)")
    )
)]
pub async fn get_contact_pages(
    State(state): State<AppState>,
    user: CurrentUser,
    axum_extra::extract::Query(q): axum_extra::extract::Query<ContactPagesQuery>,
) -> Response {
    if q.uid.len() > MAX_CONTACTS {
        return crate::calendar::bad_request("too many contacts");
    }
    let link = crate::wiki::CONTACT_LINK;
    match crate::wiki::pages_linking_to(&state.wiki, &user.user_id, link, &q.uid).await {
        Ok(pages) => Json(pages).into_response(),
        Err(e) => {
            eprintln!("[contacts] pages of a contact: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "Wiki error").into_response()
        }
    }
}

/// This module's routes that need a signed-in user, relative to `/api` (api.rs).
pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_contacts))
        .routes(routes!(save_contact, delete_contact))
        .routes(routes!(get_contact_photo))
        .routes(routes!(get_contact_vcf))
        .routes(routes!(get_contact_pages))
}

#[cfg(test)]
mod photo_tests {
    use super::*;

    #[test]
    fn only_embedded_raster_images_are_served() {
        assert!(servable_photo("data:image/jpeg;base64,AAAA"));
        assert!(servable_photo("data:IMAGE/PNG;base64,AAAA"));
        assert!(!servable_photo("data:image/svg+xml;base64,AAAA"));
        assert!(!servable_photo("data:text/html;base64,AAAA"));
        assert!(!servable_photo("https://example.com/a.jpg"));
    }

    #[test]
    fn photos_are_served_as_their_bytes_are() {
        use crate::raster_image::{AllowedImage, tests::PNG};
        let png = BASE64_STANDARD.encode(PNG);
        let html = BASE64_STANDARD.encode("<!doctype html><script>alert(1)</script>");
        for declared in ["image/png", "image/jpeg", "image/svg+xml", "text/html"] {
            let served = photo_image(&format!("data:{declared};base64,{png}"));
            assert_eq!(
                served.map(|(t, _)| t),
                Some(AllowedImage::Png),
                "{declared}"
            );
        }
        for declared in ["image/png", "image/jpeg", "image/gif", "text/html"] {
            assert!(photo_image(&format!("data:{declared};base64,{html}")).is_none());
        }
        assert!(photo_image("data:image/png;base64,not base64!").is_none());
    }

    #[test]
    fn photo_rev_changes_with_the_photo() {
        let a = photo_rev(Some("data:image/png;base64,AAAA")).unwrap();
        let b = photo_rev(Some("data:image/png;base64,AAAB")).unwrap();
        assert_eq!(a.len(), 16);
        assert_ne!(a, b);
        assert_eq!(photo_rev(Some("https://example.com/a.jpg")), None);
        assert_eq!(photo_rev(None), None);
    }
}
