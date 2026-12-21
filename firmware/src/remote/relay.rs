//! Relayed requests: one asked of the server in a session is asked of
//! this panel over loopback, its body streamed from the server, and the
//! panel's answer streamed back.

use embedded_svc::http::client::Response;
use embedded_svc::http::Method as HttpMethod;
use embedded_svc::io::{Read, Write};
use esp_idf_svc::http::client::EspHttpConnection;
use power_core::remote::{self, Identity, Method, Server, TunnelRequest};

use std::sync::LazyLock;

use power_core::relay_key::{self, RelayKey};

use super::{new_client, read_all, HttpClient, MAX_ANSWER};

/// This start's key for relayed requests (see `power_core::relay_key`).
static KEY: LazyLock<RelayKey> = LazyLock::new(|| {
    let mut random = [0u8; 16];
    // SAFETY: fills the buffer it is given, of the length given.
    unsafe { esp_idf_svc::sys::esp_fill_random(random.as_mut_ptr().cast(), random.len()) };
    RelayKey::new(random)
});

pub fn key() -> &'static RelayKey {
    &KEY
}

/// Relayed bodies pass through in pieces this big: a whole page does not
/// fit in memory next to two HTTP clients. An update has the memory it
/// needs: the services stand down before it is written (web::routes).
const CHUNK: usize = 4096;

/// Runs `request` against this panel and streams the answer back. A panel
/// that fails before answering is still answered (502), so the browser is
/// not left hanging. That answer goes through a new client in place of
/// `client`: the failure may have left `client` halfway through fetching
/// the body, where reusing it panics.
pub(super) fn serve(
    client: &mut HttpClient,
    server: &Server,
    identity: &Identity,
    request: &TunnelRequest,
) -> Result<(), String> {
    let url = format!("http://127.0.0.1{}", request.path);
    let length = request.body_len.to_string();
    let mut headers = vec![
        ("content-length", length.as_str()),
        (relay_key::HEADER, key().value()),
    ];
    if let Some(cookie) = &request.cookie {
        headers.push(("cookie", cookie));
    }
    if let Some(content_type) = &request.content_type {
        headers.push(("content-type", content_type));
    }
    let answer = new_client(false).and_then(|mut panel| {
        let mut response = ask_panel(
            &mut panel, &url, &headers, client, server, identity, request,
        )
        .map_err(|e| format!("панель не відповіла ({e})"))?;
        let status = response.status();
        let head = remote::reply_headers(|name| response.header(name).map(str::to_string));
        Ok(send_reply(
            client,
            server,
            identity,
            &request.rid,
            status,
            &head,
            &mut response,
        ))
    });
    answer.unwrap_or_else(|error| {
        log::warn!("remote {}: {error}", request.path);
        let head = "content-type: text/plain; charset=utf-8\n";
        *client = new_client(true)?;
        send_reply(
            client,
            server,
            identity,
            &request.rid,
            502,
            head,
            &mut error.as_bytes(),
        )
    })
}

/// Sends `request` to this panel, streaming its body from the server.
fn ask_panel<'a>(
    panel: &'a mut HttpClient,
    url: &'a str,
    headers: &'a [(&'a str, &'a str)],
    client: &mut HttpClient,
    server: &Server,
    identity: &Identity,
    request: &TunnelRequest,
) -> anyhow::Result<Response<&'a mut EspHttpConnection>> {
    let method = match request.method {
        Method::Get => HttpMethod::Get,
        Method::Post => HttpMethod::Post,
    };
    let mut outgoing = panel.request(method, url, headers)?;
    if request.body_len > 0 {
        let body_url = server.url(&format!("/device/body/{}", request.rid));
        let identity_headers = identity.headers();
        let mut incoming = client
            .request(HttpMethod::Get, &body_url, &identity_headers)?
            .submit()?;
        anyhow::ensure!(
            incoming.status() == 200,
            "тіло запиту недоступне ({})",
            incoming.status()
        );
        pump(&mut incoming, &mut outgoing, Some(request.body_len))?;
    }
    Ok(outgoing.submit()?)
}

/// Posts the panel's answer to the server as it is read. With no length
/// given, the body goes out in chunked encoding.
fn send_reply<R: Read>(
    client: &mut HttpClient,
    server: &Server,
    identity: &Identity,
    rid: &str,
    status: u16,
    head: &str,
    body: &mut R,
) -> Result<(), String>
where
    R::Error: std::fmt::Debug,
{
    let status = status.to_string();
    let mut headers = identity.headers().to_vec();
    headers.push(("x-status", status.as_str()));
    let url = server.url(&format!("/device/reply/{rid}"));
    (|| {
        let mut post = client.post(&url, &headers)?;
        post.write_all(head.as_bytes())?;
        post.write_all(b"\n")?;
        pump(body, &mut post, None)?;
        let mut response = post.submit()?;
        read_all(&mut response, MAX_ANSWER)?;
        anyhow::Ok(())
    })()
    .map_err(|e| format!("відповідь не надіслано ({e})"))
}

/// Copies `from` into `to` a piece at a time, never all in memory: `len`
/// bytes, or everything up to the end when no length is given.
fn pump<R: Read, W: Write>(from: &mut R, to: &mut W, len: Option<usize>) -> anyhow::Result<()>
where
    R::Error: std::fmt::Debug,
    W::Error: std::fmt::Debug,
{
    let mut chunk = vec![0u8; CHUNK];
    let mut left = len.unwrap_or(usize::MAX);
    while left > 0 {
        let want = chunk.len().min(left);
        let read = from
            .read(&mut chunk[..want])
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        if read == 0 {
            anyhow::ensure!(len.is_none(), "тіло запиту обірвалось");
            return Ok(());
        }
        to.write_all(&chunk[..read])
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        left -= read;
    }
    Ok(())
}
