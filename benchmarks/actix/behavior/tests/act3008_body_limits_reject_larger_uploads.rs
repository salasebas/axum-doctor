use std::fmt::Write as _;

use actix_behavior::{answer, send, Answer};
use actix_multipart::{
    form::{bytes::Bytes as MemoryField, tempfile::TempFile, MultipartForm, MultipartFormConfig},
    Multipart,
};
use actix_web::{
    error::ErrorImATeapot,
    http::header::CONTENT_TYPE,
    test::TestRequest,
    web::{self, Bytes, Data, FormConfig, JsonConfig, PayloadConfig},
    App, Error,
};
use futures_util::TryStreamExt as _;

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

#[derive(MultipartForm)]
struct FileUpload {
    file: TempFile,
}

#[derive(MultipartForm)]
struct MemoryUpload {
    file: MemoryField,
}

#[derive(MultipartForm)]
struct LimitedFieldUpload {
    #[multipart(limit = "1 KiB")]
    file: MemoryField,
}

#[derive(MultipartForm)]
struct GenerousFieldUpload {
    #[multipart(limit = "10 MiB")]
    file: MemoryField,
}

async fn bytes(body: Bytes) -> String {
    body.len().to_string()
}

async fn string(body: String) -> String {
    body.len().to_string()
}

async fn json(body: web::Json<String>) -> String {
    body.len().to_string()
}

async fn form(body: web::Form<Vec<(String, String)>>) -> String {
    body[0].1.len().to_string()
}

async fn file(upload: MultipartForm<FileUpload>) -> String {
    upload.file.size.to_string()
}

async fn memory(upload: MultipartForm<MemoryUpload>) -> String {
    upload.file.data.len().to_string()
}

async fn limited_field(upload: MultipartForm<LimitedFieldUpload>) -> String {
    upload.file.data.len().to_string()
}

async fn generous_field(upload: MultipartForm<GenerousFieldUpload>) -> String {
    upload.file.data.len().to_string()
}

async fn payload(mut body: web::Payload) -> Result<String, Error> {
    let mut size = 0;
    while let Some(chunk) = body.try_next().await? {
        size += chunk.len();
    }
    Ok(size.to_string())
}

async fn multipart(mut body: Multipart) -> Result<String, Error> {
    let mut size = 0;
    while let Some(mut field) = body.try_next().await? {
        while let Some(chunk) = field.try_next().await? {
            size += chunk.len();
        }
    }
    Ok(size.to_string())
}

fn every_extractor(config: &mut web::ServiceConfig) {
    config
        .route("/bytes", web::post().to(bytes))
        .route("/string", web::post().to(string))
        .route("/json", web::post().to(json))
        .route("/form", web::post().to(form))
        .route("/file", web::post().to(file))
        .route("/memory", web::post().to(memory))
        .route("/limited-field", web::post().to(limited_field))
        .route("/generous-field", web::post().to(generous_field))
        .route("/payload", web::post().to(payload))
        .route("/multipart", web::post().to(multipart));
}

fn upload(path: &str, size: usize) -> TestRequest {
    let request = TestRequest::post().uri(path);
    let content = "a".repeat(size);
    match path.rsplit('/').next().unwrap_or_default() {
        "json" => request
            .insert_header((CONTENT_TYPE, "application/json"))
            .set_payload(format!("\"{}\"", "a".repeat(size - 2))),
        "form" => request
            .insert_header((CONTENT_TYPE, "application/x-www-form-urlencoded"))
            .set_payload(format!("k={}", "a".repeat(size - 2))),
        "bytes" | "string" | "payload" => request.set_payload(content),
        _ => {
            let mut body = String::new();
            write!(
                body,
                "--cut\r\nContent-Disposition: form-data; name=\"file\"; filename=\"f\"\r\n\r\n{content}\r\n--cut--\r\n"
            )
            .expect("a string accepts writes");
            request
                .insert_header((CONTENT_TYPE, "multipart/form-data; boundary=cut"))
                .set_payload(body)
        }
    }
}

fn accepted(path: &str, size: usize) -> Answer {
    let extracted = match path {
        "/json" | "/form" => size - 2,
        _ => size,
    };
    answer(200, &extracted.to_string())
}

#[actix_web::test]
async fn default_limits_accept_the_last_byte_and_reject_the_next() {
    for (path, limit) in [
        ("/bytes", 256 * KIB),
        ("/string", 256 * KIB),
        ("/json", 2 * MIB),
        ("/form", 32 * KIB),
        ("/file", 50 * MIB),
        ("/memory", 2 * MIB),
    ] {
        let app = || App::new().configure(every_extractor);

        assert_eq!(
            send(app(), upload(path, limit)).await,
            accepted(path, limit),
            "{path}"
        );
        assert_eq!(
            send(app(), upload(path, limit + 1)).await.status,
            413,
            "{path}"
        );
    }
}

#[actix_web::test]
async fn streams_have_no_limit() {
    for path in ["/payload", "/multipart"] {
        let app = App::new()
            .app_data(PayloadConfig::new(1))
            .app_data(MultipartFormConfig::default().total_limit(1))
            .configure(every_extractor);

        assert_eq!(
            send(app, upload(path, 51 * MIB)).await,
            answer(200, &(51 * MIB).to_string()),
            "{path}"
        );
    }
}

#[actix_web::test]
async fn each_config_changes_only_its_own_extractors() {
    let size = KIB;
    let rejected = |configure: fn(&mut web::ServiceConfig)| async move {
        let mut rejected = Vec::new();
        for path in ["/bytes", "/string", "/json", "/form", "/file", "/memory"] {
            let app = App::new().configure(configure).configure(every_extractor);
            let received = send(app, upload(path, size)).await;
            if received.status == 413 {
                rejected.push(path);
            } else {
                assert_eq!(received, accepted(path, size), "{path}");
            }
        }
        rejected
    };

    assert_eq!(
        rejected(|config| {
            config.app_data(PayloadConfig::new(KIB - 1));
        })
        .await,
        ["/bytes", "/string"]
    );
    assert_eq!(
        rejected(|config| {
            config.app_data(JsonConfig::default().limit(KIB - 1));
        })
        .await,
        ["/json"]
    );
    assert_eq!(
        rejected(|config| {
            config.app_data(FormConfig::default().limit(KIB - 1));
        })
        .await,
        ["/form"]
    );
    assert_eq!(
        rejected(|config| {
            config.app_data(MultipartFormConfig::default().total_limit(KIB - 1));
        })
        .await,
        ["/file", "/memory"]
    );
    assert_eq!(
        rejected(|config| {
            config.app_data(MultipartFormConfig::default().memory_limit(KIB - 1));
        })
        .await,
        ["/memory"]
    );
}

#[actix_web::test]
async fn larger_payload_config_does_not_raise_the_other_limits() {
    let app = || {
        App::new()
            .app_data(PayloadConfig::new(100 * MIB))
            .configure(every_extractor)
    };

    assert_eq!(
        send(app(), upload("/bytes", 256 * KIB + 1)).await,
        accepted("/bytes", 256 * KIB + 1)
    );
    for (path, limit) in [
        ("/json", 2 * MIB),
        ("/form", 32 * KIB),
        ("/file", 50 * MIB),
        ("/memory", 2 * MIB),
    ] {
        assert_eq!(
            send(app(), upload(path, limit + 1)).await.status,
            413,
            "{path}"
        );
    }
}

#[actix_web::test]
async fn raising_only_the_total_keeps_the_memory_limit() {
    let app = || {
        App::new()
            .app_data(MultipartFormConfig::default().total_limit(100 * MIB))
            .configure(every_extractor)
    };

    assert_eq!(
        send(app(), upload("/file", 50 * MIB + 1)).await,
        accepted("/file", 50 * MIB + 1)
    );
    assert_eq!(
        send(app(), upload("/memory", 2 * MIB + 1)).await.status,
        413
    );
}

#[actix_web::test]
async fn field_limit_can_lower_but_not_raise_the_form_limits() {
    let app = || App::new().configure(every_extractor);

    assert_eq!(
        send(app(), upload("/limited-field", KIB)).await,
        accepted("/limited-field", KIB)
    );
    assert_eq!(
        send(app(), upload("/limited-field", KIB + 1)).await.status,
        413
    );
    assert_eq!(
        send(app(), upload("/generous-field", 2 * MIB + 1))
            .await
            .status,
        413
    );
}

#[actix_web::test]
async fn config_closest_to_the_handler_wins() {
    let app = || {
        App::new()
            .app_data(PayloadConfig::new(1))
            .route("/app", web::post().to(bytes))
            .service(
                web::scope("/scope")
                    .app_data(PayloadConfig::new(2))
                    .route("/direct", web::post().to(bytes))
                    .service(
                        web::resource("/resource")
                            .app_data(PayloadConfig::new(3))
                            .route(web::post().to(bytes)),
                    )
                    .service(
                        web::resource("/route")
                            .app_data(PayloadConfig::new(3))
                            .route(web::post().app_data(PayloadConfig::new(4)).to(bytes)),
                    ),
            )
    };
    let sized =
        |path: &str, size: usize| TestRequest::post().uri(path).set_payload("a".repeat(size));

    for (path, limit) in [
        ("/app", 1),
        ("/scope/direct", 2),
        ("/scope/resource", 3),
        ("/scope/route", 4),
    ] {
        assert_eq!(
            send(app(), sized(path, limit)).await,
            answer(200, &limit.to_string()),
            "{path}"
        );
        assert_eq!(
            send(app(), sized(path, limit + 1)).await.status,
            413,
            "{path}"
        );
    }
}

#[actix_web::test]
async fn last_config_of_one_level_wins_wherever_it_is_written() {
    fn later(config: &mut web::ServiceConfig) {
        config.app_data(PayloadConfig::new(8));
    }
    let first_alone = || {
        App::new()
            .app_data(PayloadConfig::new(1))
            .configure(every_extractor)
    };
    let app = || first_alone().configure(later);

    assert_eq!(
        send(first_alone(), upload("/bytes", 1)).await,
        accepted("/bytes", 1)
    );
    assert_eq!(send(first_alone(), upload("/bytes", 2)).await.status, 413);
    assert_eq!(
        send(app(), upload("/bytes", 8)).await,
        accepted("/bytes", 8)
    );
    assert_eq!(send(app(), upload("/bytes", 9)).await.status, 413);
}

#[actix_web::test]
async fn second_json_config_on_the_app_replaces_the_first() {
    let alone = |limit: usize| {
        App::new()
            .app_data(JsonConfig::default().limit(limit))
            .configure(every_extractor)
    };
    let replaced = |first: usize, second: usize| {
        App::new()
            .app_data(JsonConfig::default().limit(first))
            .app_data(JsonConfig::default().limit(second))
            .configure(every_extractor)
    };

    assert_eq!(
        send(alone(8 * MIB), upload("/json", 8 * MIB)).await,
        accepted("/json", 8 * MIB)
    );
    assert_eq!(
        send(replaced(8 * MIB, KIB), upload("/json", KIB)).await,
        accepted("/json", KIB)
    );
    assert_eq!(
        send(replaced(8 * MIB, KIB), upload("/json", KIB + 1))
            .await
            .status,
        413
    );

    assert_eq!(
        send(alone(KIB), upload("/json", KIB)).await,
        accepted("/json", KIB)
    );
    assert_eq!(send(alone(KIB), upload("/json", KIB + 1)).await.status, 413);
    assert_eq!(
        send(replaced(KIB, 8 * MIB), upload("/json", 8 * MIB)).await,
        accepted("/json", 8 * MIB)
    );
}

#[actix_web::test]
async fn second_json_config_drops_the_error_handler_of_the_first() {
    let first_alone = || {
        App::new()
            .app_data(
                JsonConfig::default()
                    .limit(KIB)
                    .error_handler(|error, _| ErrorImATeapot(error)),
            )
            .configure(every_extractor)
    };
    let replaced = first_alone().app_data(JsonConfig::default().limit(KIB));

    assert_eq!(
        send(first_alone(), upload("/json", KIB + 1)).await.status,
        418
    );
    assert_eq!(send(replaced, upload("/json", KIB + 1)).await.status, 413);
}

#[actix_web::test]
async fn plain_config_on_the_app_beats_a_config_in_data_on_the_resource() {
    let resource = || {
        web::resource("/bytes")
            .app_data(Data::new(PayloadConfig::new(8)))
            .route(web::post().to(bytes))
    };
    let only_data = || App::new().service(resource());
    let both = App::new()
        .app_data(PayloadConfig::new(1))
        .service(resource());

    assert_eq!(
        send(only_data(), upload("/bytes", 8)).await,
        accepted("/bytes", 8)
    );
    assert_eq!(send(only_data(), upload("/bytes", 9)).await.status, 413);
    assert_eq!(send(both, upload("/bytes", 8)).await.status, 413);
}

#[actix_web::test]
async fn announced_length_is_rejected_before_the_body_arrives() {
    for (path, limit) in [
        ("/bytes", 256 * KIB),
        ("/string", 256 * KIB),
        ("/json", 2 * MIB),
        ("/form", 32 * KIB),
    ] {
        let request = upload(path, 2).insert_header(("content-length", limit + 1));
        let Answer { status, .. } = send(App::new().configure(every_extractor), request).await;

        assert_eq!(status, 413, "{path}");
    }
}
