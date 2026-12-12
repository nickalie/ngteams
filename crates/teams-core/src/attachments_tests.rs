//! End-to-end upload and Send's direct grant, with handwritten service answers and the synthetic permissions fixture.
use super::{Uploads, upload};
use crate::Outbox;
use serde_json::json;
use std::sync::Arc;
use teams_auth::{secrets::Secret, token::TokenError};
use teams_proto::{Author, Client, Credentials, HttpTransport};
use teams_proto::{Mri, one_to_one_id};
use wiremock::{
    Mock, MockServer, Request, ResponseTemplate,
    matchers::{method, path},
};
const A: &str = "8:orgid:00000000-0000-4000-8000-00000000000a";
const B: &str = "8:orgid:00000000-0000-4000-8000-00000000000b";
const D: &str = "8:orgid:00000000-0000-4000-8000-00000000000d";
const SITE: &str = "https://madeup-my.sharepoint.com/personal/lab_a/";
const DRIVE: &str = "/personal/lab_a/_api/v2.0/drive";
const ITEM: &str = "/personal/lab_a/_api/v2.0/sites/root/items/00000000-0000-4000-8000-000000000001/driveItem";
struct Tokens;
impl Credentials for Tokens {
    fn bearer(&self, _: &str) -> impl std::future::Future<Output = Result<Secret, TokenError>> + Send {
        std::future::ready(Ok(Secret::new("placeholder")))
    }
    async fn bearer_rejected(&self, audience: &str, _: &Secret) -> Result<Secret, TokenError> {
        self.bearer(audience).await
    }
}
async fn get(server: &MockServer, url: &str, body: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path(url))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}
/// A folder and file shared by an inherited link, a site group, a group and an invitation: Teams attaches to it.
fn shared_folder() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/graph/chat-files-permissions.json"
    ))
    .unwrap()
}
fn reads_grants_or_owner(request: &Request) -> bool {
    request.url.path() == DRIVE || request.url.path().ends_with("/permissions")
}
type NativeClient = Arc<Client<HttpTransport<Tokens>>>;
type NativeOutbox = Arc<Outbox<HttpTransport<Tokens>>>;
fn native(server: &MockServer) -> (NativeClient, NativeOutbox) {
    let transport = || {
        HttpTransport::with_mock_origin(
            Arc::new(Tokens),
            "https://teams.microsoft.com/api/chatsvc/amer",
            &server.uri(),
        )
        .unwrap()
        .for_account(Mri::new(A))
        .with_middle_tier("https://teams.microsoft.com/api/mt/part/amer-01")
        .unwrap()
    };
    let client = Arc::new(Client::new(transport()));
    let outbox = Arc::new(Outbox::new(Arc::new(transport()), Author::new(Mri::new(A), "A")));
    (client, outbox)
}
async fn mock_upload(server: &MockServer) {
    get(server, "/v1.0/me/drive", json!({"webUrl":format!("{SITE}Documents")})).await;
    get(
        server,
        "/v1.0/me",
        json!({"id":A.strip_prefix("8:orgid:").unwrap(),"userPrincipalName":"a@lab.example.test"}),
    )
    .await;
    get(
        server,
        &format!("{DRIVE}/root:/Microsoft%20Teams%20Chat%20Files:/permissions"),
        shared_folder(),
    )
    .await;
    get(server, &format!("{ITEM}/permissions"), shared_folder()).await;
    let uploaded = json!({"id":"ABC1","name":"renamed.txt","size":3,"webUrl":format!("{SITE}Documents/renamed.txt"),"parentReference":{"driveId":"drive1"},"sharepointIds":{"listItemUniqueId":"00000000-0000-4000-8000-000000000001"}});
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(201).set_body_json(uploaded))
        .mount(server)
        .await;
}
async fn mock_recipients(server: &MockServer, peer: &str, group: bool) -> String {
    let chat = if group {
        "19:synthetic@thread.v2".to_owned()
    } else {
        one_to_one_id(A, peer).unwrap()
    };
    get(
        server,
        &format!("/api/chatsvc/amer/v1/threads/{chat}"),
        json!({"id":chat,"members":[{"id":A},{"id":peer}]}),
    )
    .await;
    get(
        server,
        &format!("/v1.0/users/{}", peer.strip_prefix("8:orgid:").unwrap()),
        json!({"id":peer.strip_prefix("8:orgid:").unwrap(),"userPrincipalName":"recipient@example.test"}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/api/mt/part/amer-01/beta/users/fetchShortProfile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "IUserIdentity", "value": [{"mri": peer, "userPrincipalName": "recipient@example.test"}]
        })))
        .mount(server)
        .await;
    if group {
        get(
            server,
            &format!("/api/chatsvc/amer/v1/threads/{chat}/members"),
            json!({"members":[{"id":A},{"id":peer},{"id":teams_proto::TEAMS_ECHO_BOT_MRI}],"totalMemberCount":3,"isDeleted":false}),
        ).await;
    }
    chat
}

async fn mock_share(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path(format!("{ITEM}/invite")))
        .respond_with(move |request: &Request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(body["requireSignIn"], true);
            assert_eq!(body["sendInvitation"], false);
            ResponseTemplate::new(200).set_body_json(json!({"value":[]}))
        })
        .mount(server)
        .await;
}

async fn count(server: &MockServer, matches: impl Fn(&Request) -> bool) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| matches(request))
        .count()
}

async fn staged(server: &MockServer, client: &NativeClient, outbox: &NativeOutbox) -> teams_proto::UploadedFile {
    mock_upload(server).await;
    let temp = tempfile::tempdir().unwrap();
    let local_file = temp.path().join("demo.txt");
    std::fs::write(&local_file, b"abc").unwrap();
    let file = upload(client, outbox, local_file).await.unwrap();
    assert_eq!((file.name(), file.size()), ("renamed.txt", 3));
    assert_eq!(count(server, |request| request.method.as_str() == "PUT").await, 1);
    assert_eq!(
        count(server, |request| request.method.as_str() == "POST").await,
        0,
        "staging never shares"
    );
    file
}

async fn private_attachment_to(peer: &str, group: bool) {
    let server = MockServer::start().await;
    let (client, outbox) = native(&server);
    let file = staged(&server, &client, &outbox).await;
    let chat = mock_recipients(&server, peer, group).await;
    mock_share(&server).await;
    Uploads::new(client, outbox).share(&chat, &[file]).await.unwrap();
    let invite = |request: &Request| request.method.as_str() == "POST" && request.url.path().ends_with("/invite");
    assert_eq!(count(&server, invite).await, 1);
    assert_eq!(
        count(&server, reads_grants_or_owner).await,
        0,
        "Teams reads no drive owner and no permissions before it uploads or shares"
    );
}

#[tokio::test]
async fn a_folder_shared_by_a_link_or_a_group_uploads_then_send_shares_once_with_the_chat_members() {
    private_attachment_to(B, false).await;
}

#[tokio::test]
async fn a_normal_account_shares_with_its_actual_recipient_without_a_lab_roster() {
    private_attachment_to(D, false).await;
}

#[tokio::test]
async fn a_group_share_uses_complete_current_people_and_does_not_grant_service_bots() {
    private_attachment_to(B, true).await;
}

#[tokio::test]
async fn an_office_file_whose_web_url_opens_it_in_the_browser_uploads_and_shares() {
    let server = MockServer::start().await;
    let (client, outbox) = native(&server);
    mock_upload(&server).await;
    let path = format!("{SITE}Documents/Microsoft%20Teams%20Chat%20Files/report.xlsx");
    override_reply(
        &server,
        "PUT",
        &format!("{DRIVE}/root:/Microsoft%20Teams%20Chat%20Files/report.xlsx:/content"),
        ResponseTemplate::new(201).set_body_json(json!({"id":"ABC1","name":"report.xlsx","size":3,
            "webUrl":format!("{SITE}_layouts/15/Doc.aspx?sourcedoc=%7B00000000-0000-4000-8000-000000000001%7D&file=report.xlsx&action=default&mobileredirect=true"),
            "webDavUrl":path,"parentReference":{"driveId":"drive1"},
            "sharepointIds":{"listItemUniqueId":"00000000-0000-4000-8000-000000000001"}})),
    )
    .await;
    let temp = tempfile::tempdir().unwrap();
    let local_file = temp.path().join("report.xlsx");
    std::fs::write(&local_file, b"abc").unwrap();
    let file = upload(&client, &outbox, local_file).await.unwrap();
    assert_eq!(file.entry()["objectUrl"], path);
    let chat = mock_recipients(&server, B, false).await;
    mock_share(&server).await;
    Uploads::new(client, outbox).share(&chat, &[file]).await.unwrap();
}

#[tokio::test]
async fn incomplete_or_changed_recipient_evidence_never_creates_a_share() {
    for members in [
        json!({"members":[{"id":A},{"id":B}],"continuationToken":"more"}),
        json!({"members":[{"id":B}],"totalMemberCount":1}),
        json!({"members":[{"id":A},{"id":B}],"totalMemberCount":3}),
    ] {
        let server = MockServer::start().await;
        let (client, outbox) = native(&server);
        mock_upload(&server).await;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("demo.txt");
        std::fs::write(&path, b"abc").unwrap();
        let file = upload(&client, &outbox, path).await.unwrap();
        mock_recipients(&server, B, true).await;
        mock_share(&server).await;
        override_reply(
            &server,
            "GET",
            "/api/chatsvc/amer/v1/threads/19:synthetic@thread.v2/members",
            ResponseTemplate::new(200).set_body_json(members),
        )
        .await;
        assert!(
            Uploads::new(client, outbox)
                .share("19:synthetic@thread.v2", &[file])
                .await
                .is_err()
        );
        assert!(!server.received_requests().await.unwrap().iter().any(|request| {
            request.method.as_str() == "POST"
                && (request.url.path().ends_with("/invite") || request.url.path().ends_with("/fetchShortProfile"))
        }));
    }
}

async fn override_reply(server: &MockServer, verb: &str, route: &str, response: ResponseTemplate) {
    Mock::given(method(verb))
        .and(path(route))
        .respond_with(response)
        .with_priority(1)
        .mount(server)
        .await;
}
async fn rejects_upload(fault: &str) {
    let server = MockServer::start().await;
    let (client, outbox) = native(&server);
    mock_upload(&server).await;
    let (verb, route, response) = match fault {
        "drive-status" => ("GET", "/v1.0/me/drive", ResponseTemplate::new(403)),
        "drive-json" => (
            "GET",
            "/v1.0/me/drive",
            ResponseTemplate::new(200).set_body_string("not json"),
        ),
        "drive-site" => (
            "GET",
            "/v1.0/me/drive",
            ResponseTemplate::new(200).set_body_json(json!({"webUrl":"https://unrelated.example/file"})),
        ),
        "upload-status" => (
            "PUT",
            "/personal/lab_a/_api/v2.0/drive/root:/Microsoft%20Teams%20Chat%20Files/demo.txt:/content",
            ResponseTemplate::new(403),
        ),
        "upload-json" => (
            "PUT",
            "/personal/lab_a/_api/v2.0/drive/root:/Microsoft%20Teams%20Chat%20Files/demo.txt:/content",
            ResponseTemplate::new(201).set_body_string("not json"),
        ),
        _ => panic!("unknown fault {fault}"),
    };
    override_reply(&server, verb, route, response).await;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("demo.txt");
    std::fs::write(&path, b"abc").unwrap();
    let error = upload(&client, &outbox, path).await.unwrap_err();
    assert!(
        matches!(error, crate::EngineError::Attachment { .. }),
        "{fault}: {error:?}"
    );
    let sent = server.received_requests().await.unwrap();
    assert!(!sent.iter().any(|r| r.method.as_str() == "POST"));
    assert_eq!(
        sent.iter().filter(|r| r.method.as_str() == "PUT").count(),
        usize::from(fault.starts_with("upload-")),
        "{fault}"
    );
}
#[tokio::test]
async fn native_upload_requires_a_readable_own_drive() {
    for fault in ["drive-status", "drive-json", "drive-site"] {
        rejects_upload(fault).await;
    }
}
#[tokio::test]
async fn native_upload_requires_a_valid_service_confirmation() {
    for fault in ["upload-status", "upload-json"] {
        rejects_upload(fault).await;
    }
}
fn staged_file() -> teams_proto::UploadedFile {
    teams_proto::UploadedFile::from_upload(&teams_proto::DriveSite::from_web_url(SITE).unwrap(),&json!({"id":"ABC1","name":"demo.txt","size":3,"webUrl":format!("{SITE}Documents/demo.txt"),"parentReference":{"driveId":"drive1"},"sharepointIds":{"listItemUniqueId":"00000000-0000-4000-8000-000000000001"}}).to_string().into_bytes()).unwrap()
}
#[tokio::test]
async fn native_share_requires_every_current_recipient_to_have_a_readable_address() {
    for response in [
        ResponseTemplate::new(403),
        ResponseTemplate::new(200).set_body_string("not json"),
        ResponseTemplate::new(200).set_body_json(json!({"value":[]})),
        ResponseTemplate::new(200).set_body_json(json!({"type":"IUserIdentity","value":[{"mri":B}]})),
    ] {
        let server = MockServer::start().await;
        let (client, outbox) = native(&server);
        let chat = mock_recipients(&server, B, false).await;
        override_reply(
            &server,
            "POST",
            "/api/mt/part/amer-01/beta/users/fetchShortProfile",
            response,
        )
        .await;
        assert!(
            Uploads::new(client, outbox)
                .share(&chat, &[staged_file()])
                .await
                .is_err()
        );
        assert!(
            !server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .any(|r| r.url.path().ends_with("/invite"))
        );
    }
}
#[tokio::test]
async fn a_file_sent_to_the_account_s_own_notes_is_shared_with_nobody() {
    let server = MockServer::start().await;
    let (client, outbox) = native(&server);
    Uploads::new(client, outbox)
        .share(crate::NOTES, &[staged_file()])
        .await
        .unwrap();
    assert!(
        server.received_requests().await.unwrap().is_empty(),
        "no member read and no grant: nobody else is in the notes"
    );
}
#[tokio::test]
async fn a_refused_invite_keeps_the_share_text_for_every_status() {
    for status in [413, 503, 507] {
        let server = MockServer::start().await;
        let (client, outbox) = native(&server);
        mock_upload(&server).await;
        let chat = mock_recipients(&server, B, false).await;
        mock_share(&server).await;
        override_reply(
            &server,
            "POST",
            &format!("{ITEM}/invite"),
            ResponseTemplate::new(status),
        )
        .await;
        let error = Uploads::new(client, outbox)
            .share(&chat, &[staged_file()])
            .await
            .unwrap_err();
        assert!(
            matches!(&error, crate::EngineError::Attachment { why } if why == "The file couldn't be shared. Try again."),
            "{status}: {error:?}"
        );
    }
}
