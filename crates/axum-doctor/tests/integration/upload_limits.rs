mod exports;
mod services;

use axum_doctor::Diagnostic;

use crate::support::findings;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn scan_rule(id: &str, source: &str) -> Result<Vec<Diagnostic>> {
    scan_files(id, [("lib.rs", source)])
}

fn scan_files<'a>(
    id: &str,
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Vec<Diagnostic>> {
    let files = files
        .into_iter()
        .map(|(file, source)| (format!("src/{file}"), source))
        .collect::<Vec<_>>();
    let files = files
        .iter()
        .map(|(path, source)| (path.as_str(), *source))
        .collect::<Vec<_>>();
    findings(&files, id, "")
}

fn check_cases(id: &str, cases: &[(&str, &str, bool)]) -> Result<()> {
    let root = (0..cases.len())
        .map(|i| format!("pub mod case_{i};\n"))
        .collect::<String>();
    let mut files = cases
        .iter()
        .enumerate()
        .map(|(i, (_, source, _))| (format!("case_{i}.rs"), (*source).to_owned()))
        .collect::<Vec<_>>();
    files.push(("lib.rs".into(), root));
    let findings = scan_files(
        id,
        files
            .iter()
            .map(|(name, text)| (name.as_str(), text.as_str())),
    )?;
    for (i, (case, _, expected)) in cases.iter().enumerate() {
        let file = format!("src/case_{i}.rs");
        let count = findings
            .iter()
            .filter(|finding| {
                finding
                    .span
                    .as_ref()
                    .is_some_and(|span| span.file.as_str() == file)
            })
            .count();
        assert_eq!(count, usize::from(*expected), "{case}: {findings:?}");
    }
    Ok(())
}

fn route(check: &str, layer: &str) -> String {
    format!(
        r#"
use axum::{{Router, extract::{{DefaultBodyLimit, Multipart}}, routing::post}};
const MIB: usize = 1 << 20;
const LARGE: usize = 8 * MIB;
const SMALL: usize = 256 * 1024;
async fn upload(mut form: Multipart) {{
    while let Some(field) = form.next_field().await.unwrap() {{
        let data = field.bytes().await.unwrap();
        {check}
    }}
}}
pub fn router() -> Router {{ Router::new().route("/", post(upload)){layer} }}
"#
    )
}

#[test]
fn uploads_need_a_limit_that_matches_their_own() -> Result<()> {
    let form = |request: &str| {
        format!(
            r#"
use axum::{{body::Body, extract::{{FromRequest, Multipart, Request}}}};
pub async fn read(parts: axum::http::request::Parts, body: Body) {{
    {request}
    let mut form = Multipart::from_request(request, &()).await.unwrap();
    while let Some(field) = form.next_field().await.unwrap() {{
        if field.bytes().await.unwrap().len() > 1 << 30 {{ return; }}
    }}
}}
"#
        )
    };
    let wrapped = format!("let x = {}0{};", "Some(".repeat(35), ")".repeat(35));
    check_cases(
        "AXD3008",
        &[
            ("large limit", &route("if data.len() > LARGE { return; }", ""), true),
            ("reversed comparison", &route("if LARGE < data.len() { return; }", ""), true),
            ("small limit", &route("if data.len() > SMALL { return; }", ""), false),
            (
                "number from a field",
                &route("let user_id: u64 = parse(data); if user_id > 3_000_000 { return; }", ""),
                false,
            ),
            (
                "named length",
                &route("let size = data.len() as u64; if size > LARGE as u64 { return; }", ""),
                true,
            ),
            (
                "size added up over the chunks",
                &route("let mut total = 0; while let Some(chunk) = field.chunk().await.unwrap() { if total > LARGE { return; } total += chunk.len(); }", ""),
                true,
            ),
            (
                "buffer filled from the chunks",
                &route("let mut buffer = Vec::new(); while let Some(chunk) = field.chunk().await.unwrap() { buffer.extend_from_slice(&chunk); if buffer.len() > LARGE { return; } }", ""),
                true,
            ),
            (
                "length of other data",
                &route("if CATALOG.len() > LARGE { return; }", ""),
                false,
            ),
            ("decompressed data", &route("let decoded = decompress(&data); if decoded.len() > LARGE { return; }", ""), false),
            ("decompressed by a method", &route("let decoded = data.decompress(); if decoded.len() > LARGE { return; }", ""), false),
            ("decompressed in place", &route("let mut data = data; data = decompress(&data); if data.len() > LARGE { return; }", ""), false),
            ("decompressed through a reference", &route("let mut data = data; inflate(&mut data); if data.len() > LARGE { return; }", ""), false),
            ("decompressed into a buffer", &route("let mut out = Vec::new(); GzDecoder::new(&data[..]).read_to_end(&mut out); if out.len() > LARGE { return; }", ""), false),
            ("decompressed on one path", &route("let data = match kind { Kind::Gzip => decompress(&data), _ => data }; if data.len() > LARGE { return; }", ""), false),
            ("decompressed in one branch", &route("let out; if gzip { out = decompress(&data); } else { out = data.to_vec(); } if out.len() > LARGE { return; }", ""), false),
            ("decompressed in one arm", &route("let out; match kind { Kind::Gzip => out = decompress(&data), _ => out = data.to_vec() } if out.len() > LARGE { return; }", ""), false),
            ("decompressed without an else", &route("let mut out = decompress(&data); if plain { out = data.to_vec(); } if out.len() > LARGE { return; }", ""), false),
            ("decompressed into a buffer in one branch", &route("let mut out = Vec::new(); if gzip { out.extend(decompress(&data)); } else { out.extend(&data); } if out.len() > LARGE { return; }", ""), false),
            ("decompressed before a break", &route("let mut out = data.to_vec(); loop { if gzip { out = decompress(&data); break; } out = data.to_vec(); } if out.len() > LARGE { return; }", ""), false),
            ("copied in every branch", &route("let out; if text { out = data.to_vec(); } else { out = data.clone(); } if out.len() > LARGE { return; }", ""), true),
            ("other branch returns", &route("let out; if gzip { out = decompress(&data); return; } else { out = data.to_vec(); } if out.len() > LARGE { return; }", ""), true),
            ("other branch panics", &route("let out; if gzip { out = decompress(&data); panic!(); } else { out = data.to_vec(); } if out.len() > LARGE { return; }", ""), true),
            ("kept in one branch", &route("let mut out = None; if named { out = Some(data); } let out = out.unwrap(); if out.len() > LARGE { return; }", ""), true),
            ("buffer filled in one branch", &route("let mut out = Vec::new(); if named { out.extend_from_slice(&data); } if out.len() > LARGE { return; }", ""), true),
            ("size of something else", &route("let pixels = data.len().pow(2); if pixels > LARGE { return; }", ""), false),
            ("copied data", &route("let copy = Vec::from(data.to_vec()); if copy.len() > LARGE { return; }", ""), true),
            ("read under a deadline", &route("let data = match timeout(LIMIT, field.bytes()).await { Ok(Ok(data)) => data, _ => return }; if data.len() > LARGE { return; }", ""), true),
            ("deeply wrapped value", &route(&wrapped, ""), false),
            ("no limit in code", &route("", ""), false),
            ("unresolved limit", &route("if data.len() > config.max { return; }", ""), false),
            (
                "raised limit",
                &route("if data.len() > LARGE { return; }", ".layer(DefaultBodyLimit::max(LARGE))"),
                false,
            ),
            (
                "rebuilt request",
                &form("let request = Request::builder().header(\"a\", \"b\").body(body).unwrap();"),
                true,
            ),
            (
                "original parts",
                &form("let request = Request::from_parts(parts, body);"),
                false,
            ),
            (
                "copied extensions",
                &form("let mut request = Request::builder().body(body).unwrap(); *request.extensions_mut() = parts.extensions;"),
                false,
            ),
        ],
    )
}

#[test]
fn upload_sizes_follow_the_value_of_an_expression() -> Result<()> {
    let shapes = [
        ("match", "let body = match field.bytes().await { Ok(raw) => READ, Err(e) => { return fail(e); } };"),
        ("match with an empty arm", "let body = match field.bytes().await { Ok(raw) => READ, Err(_) => Bytes::new() };"),
        ("nested match", "let body = match timeout(LIMIT, field.bytes()).await { Ok(read) => match read { Ok(raw) => READ, Err(_) => continue }, Err(_) => panic!() };"),
        ("if let", "let body = if let Ok(raw) = field.bytes().await { READ } else { return };"),
        ("else if", "let body = if skip { return } else if let Ok(raw) = field.bytes().await { READ } else { return };"),
        ("block", "let body = { let raw = field.bytes().await.unwrap(); READ };"),
        ("let else", "let Ok(body) = (match field.bytes().await { Ok(raw) => Ok(READ), Err(_) => continue }) else { return };"),
        ("closure", "let body = field.bytes().await.map(|raw| READ).unwrap();"),
        ("closure with a block", "let body = field.bytes().await.map(|raw| { let inner = READ; inner }).unwrap();"),
        ("assignment", "let body; body = match field.bytes().await { Ok(raw) => READ, Err(_) => return };"),
        ("method on a match", "let body = match field.bytes().await { Ok(raw) => Some(READ), Err(_) => return }.unwrap();"),
    ];
    let mut cases = Vec::new();
    for (name, shape) in shapes {
        for (read, expected) in [
            ("raw", true),
            ("raw.to_vec()", true),
            ("decompress(&raw)", false),
        ] {
            let check = format!(
                "{} if body.len() > LARGE {{ return; }}",
                shape.replace("READ", read)
            );
            cases.push((format!("{name}: {read}"), route(&check, ""), expected));
        }
    }
    for (name, check, expected) in [
        ("compared match", "if match field.bytes().await { Ok(raw) => raw.len(), Err(_) => return } > LARGE { return; }", true),
        ("compared match of other data", "if match field.bytes().await { Ok(raw) => decompress(&raw).len(), Err(_) => return } > LARGE { return; }", false),
        ("compared if", "if (if let Ok(raw) = field.bytes().await { raw.len() } else { return }) > LARGE { return; }", true),
        ("compared if of other data", "if (if let Ok(raw) = field.bytes().await { decompress(&raw).len() } else { return }) > LARGE { return; }", false),
        ("size from a closure", "if field.bytes().await.map(|raw| raw.len()).unwrap() > LARGE { return; }", true),
        ("decompressed in one branch", "let body = if gzip { decompress(&data) } else { let raw = data; raw }; if body.len() > LARGE { return; }", false),
        ("decompressed before a labeled break", "let body = 'read: { let raw = data; if gzip { break 'read decompress(&raw); } raw }; if body.len() > LARGE { return; }", false),
        ("decompressed before a closure returns", "let body = field.bytes().await.map(|raw| { if gzip { return decompress(&raw); } raw }).unwrap(); if body.len() > LARGE { return; }", false),
        ("inner name of other data", "let raw = decompress(&data); let body = { let raw = data; raw }; if raw.len() > LARGE { return; }", false),
    ] {
        cases.push((name.to_owned(), route(check, ""), expected));
    }
    let cases = cases
        .iter()
        .map(|(name, source, expected)| (name.as_str(), source.as_str(), *expected))
        .collect::<Vec<_>>();
    check_cases("AXD3008", &cases)
}

#[test]
fn upload_errors_keep_the_payload_status() -> Result<()> {
    let source = |read: &str, layer: &str| {
        format!(
            r#"
use axum::{{Router, extract::{{DefaultBodyLimit, Multipart}}, http::{{header, HeaderMap, StatusCode}}, routing::post}};
async fn upload(headers: HeaderMap, mut form: Multipart) -> Result<(), StatusCode> {{
    {read}
    Ok(())
}}
async fn drain(form: &mut Multipart) -> Result<(), StatusCode> {{
    form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok(())
}}
pub fn router() -> Router {{ Router::new().route("/", post(upload)){layer} }}
"#
        )
    };
    let flattened = "form.next_field().await.map_err(|_| StatusCode::BAD_REQUEST)?;";
    check_cases(
        "AXD3009",
        &[
            ("map_err", &source(flattened, ""), true),
            (
                "match",
                &source("match form.next_field().await { Ok(_) => {} Err(e) => { log!(\"{e}\"); return Err(StatusCode::BAD_REQUEST) } }", ""),
                true,
            ),
            (
                "another status on one path",
                &source("form.next_field().await.map_err(|_| if retry { StatusCode::BAD_REQUEST } else { StatusCode::PAYLOAD_TOO_LARGE })?;", ""),
                false,
            ),
            (
                "another status returned early",
                &source("match form.next_field().await { Ok(_) => {} Err(_) => { if large { return Err(StatusCode::PAYLOAD_TOO_LARGE); } return Err(StatusCode::BAD_REQUEST); } }", ""),
                false,
            ),
            (
                "bad request on every path",
                &source("form.next_field().await.map_err(|_| match kind { Kind::A => (StatusCode::BAD_REQUEST, \"a\"), _ => { log(); (StatusCode::BAD_REQUEST, \"b\") } })?;", ""),
                true,
            ),
            ("helper", &source("drain(&mut form).await?;", ""), true),
            (
                "raised limit",
                &source(flattened, ".layer(DefaultBodyLimit::max(99))"),
                true,
            ),
            (
                "disabled limit",
                &source(flattened, ".layer(DefaultBodyLimit::disable())"),
                false,
            ),
            (
                "disabled outside a maximum",
                &source(flattened, ".layer(DefaultBodyLimit::max(99)).layer(DefaultBodyLimit::disable())"),
                true,
            ),
            (
                "maximum outside a disabled limit",
                &source(flattened, ".layer(DefaultBodyLimit::disable()).layer(DefaultBodyLimit::max(99))"),
                false,
            ),
            (
                "cap around a disabled limit",
                &source(flattened, ".layer(DefaultBodyLimit::disable()).layer(tower_http::limit::RequestBodyLimitLayer::new(99))"),
                true,
            ),
            (
                "layer the scan cannot follow",
                &source(flattened, ".layer(sdk::stack())"),
                false,
            ),
            (
                "guarded arm",
                &source("match form.next_field().await { Ok(_) => {} Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => return Err(e.status()), Err(_) => return Err(StatusCode::BAD_REQUEST) }", ""),
                false,
            ),
            (
                "error classified elsewhere",
                &source("form.next_field().await.map_err(|e| classify(&e, StatusCode::BAD_REQUEST))?;", ""),
                false,
            ),
            (
                "length checked first",
                &source(&format!("if too_long(headers.get(header::CONTENT_LENGTH)) {{ return Err(StatusCode::PAYLOAD_TOO_LARGE); }} {flattened}"), ""),
                false,
            ),
        ],
    )
}
