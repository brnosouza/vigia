use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use reqwest::blocking::Client;
use roxmltree::Document;
use sha1::{Digest, Sha1};
use std::{
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    time::{Duration, Instant},
};
use uuid::Uuid;

const DEVICE_NS: &str = "http://www.onvif.org/ver10/device/wsdl";
const MEDIA_NS: &str = "http://www.onvif.org/ver10/media/wsdl";
const PTZ_NS: &str = "http://www.onvif.org/ver20/ptz/wsdl";
const DISCOVERY_ADDR: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 3702);

/// Discover ONVIF device service URLs on the local network. Returns URLs, not camera credentials.
pub fn discover() -> Result<Vec<String>> {
    let socket = UdpSocket::bind("0.0.0.0:0").context("bind ONVIF discovery socket")?;
    socket.set_read_timeout(Some(Duration::from_millis(250)))?;
    let probe = discovery_probe(Uuid::new_v4());
    socket.send_to(probe.as_bytes(), DISCOVERY_ADDR)?;
    let until = Instant::now() + Duration::from_secs(3);
    let mut buf = [0u8; 65535];
    let mut out = Vec::new();
    while Instant::now() < until {
        match socket.recv_from(&mut buf) {
            Ok((n, _)) => {
                if let Ok(doc) = Document::parse(&String::from_utf8_lossy(&buf[..n])) {
                    for node in doc
                        .descendants()
                        .filter(|n| n.is_element() && n.tag_name().name() == "XAddrs")
                    {
                        for url in node.text().unwrap_or("").split_whitespace() {
                            if safe_http_url(url).is_ok() && !out.iter().any(|v| v == url) {
                                out.push(url.to_string());
                            }
                        }
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(out)
}

fn discovery_probe(id: Uuid) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>urn:uuid:{}</w:MessageID><w:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"#,
        id
    )
}

pub struct Session {
    pub uri: String,
    pub ptz: bool,
    endpoint: String,
    profile: String,
    user: String,
    password: String,
    client: Client,
}

/// Authenticate with ONVIF, fetch RTSP URI, and discover whether PTZ service exists.
pub fn connect(url: &str, user: &str, password: &str) -> Result<Session> {
    let url = safe_http_url(url)?;
    let client = Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let device_xml = call(
        &client,
        &url,
        DEVICE_NS,
        "GetCapabilities",
        &wsse(
            user,
            password,
            "<tds:GetCapabilities><tds:Category>All</tds:Category></tds:GetCapabilities>",
        ),
    )?;
    let device = Document::parse(&device_xml).context("invalid ONVIF capabilities XML")?;
    let media = service_xaddr(&device, "Media").unwrap_or_else(|| url.clone());
    let media = same_host_url(&media, &url)?;
    let ptz_endpoint = service_xaddr(&device, "PTZ")
        .map(|endpoint| same_host_url(&endpoint, &url))
        .transpose()?;
    let caps_xml = call(
        &client,
        &media,
        MEDIA_NS,
        "GetProfiles",
        &wsse(user, password, "<trt:GetProfiles/>"),
    )?;
    let caps = Document::parse(&caps_xml).context("invalid ONVIF profiles XML")?;
    let profile = caps
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "Profiles")
        .map(|n| n.attribute("token").unwrap_or("Profile_1").to_string())
        .ok_or_else(|| anyhow!("camera returned no media profile"))?;
    let body = format!(
        "<trt:GetStreamUri><trt:StreamSetup><tt:Stream>RTP-Unicast</tt:Stream><tt:Transport><tt:Protocol>RTSP</tt:Protocol></tt:Transport></trt:StreamSetup><trt:ProfileToken>{}</trt:ProfileToken></trt:GetStreamUri>",
        xml_escape(&profile)
    );
    let stream_xml = call(
        &client,
        &media,
        MEDIA_NS,
        "GetStreamUri",
        &wsse(user, password, &body),
    )?;
    let stream = Document::parse(&stream_xml).context("invalid ONVIF stream URI XML")?;
    let uri = stream
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "Uri")
        .and_then(|n| n.text())
        .ok_or_else(|| anyhow!("camera returned no stream URI"))?
        .to_string();
    let uri = validate_stream_url(&uri, &url)?;
    Ok(Session {
        uri,
        ptz: ptz_endpoint.is_some(),
        endpoint: ptz_endpoint.unwrap_or_default(),
        profile,
        user: user.into(),
        password: password.into(),
        client,
    })
}

impl Session {
    /// Nudge PTZ axes for 250 ms. Values clamp to ONVIF normalized velocity bounds.
    pub fn step(&self, x: f32, y: f32, z: f32) -> Result<()> {
        if !self.ptz {
            bail!("camera has no PTZ service");
        }
        let x = x.clamp(-1.0, 1.0);
        let y = y.clamp(-1.0, 1.0);
        let z = z.clamp(-1.0, 1.0);
        let body = format!(
            "<tptz:ContinuousMove><tptz:ProfileToken>{}</tptz:ProfileToken><tptz:Velocity><tt:PanTilt x=\"{x}\" y=\"{y}\"/><tt:Zoom x=\"{z}\"/></tptz:Velocity><tptz:Timeout>PT0.25S</tptz:Timeout></tptz:ContinuousMove>",
            xml_escape(&self.profile)
        );
        call(
            &self.client,
            &self.endpoint,
            PTZ_NS,
            "ContinuousMove",
            &wsse(&self.user, &self.password, &body),
        )?;
        std::thread::sleep(Duration::from_millis(250));
        let body = format!(
            "<tptz:Stop><tptz:ProfileToken>{}</tptz:ProfileToken><tptz:PanTilt>true</tptz:PanTilt><tptz:Zoom>true</tptz:Zoom></tptz:Stop>",
            xml_escape(&self.profile)
        );
        call(
            &self.client,
            &self.endpoint,
            PTZ_NS,
            "Stop",
            &wsse(&self.user, &self.password, &body),
        )?;
        Ok(())
    }
}

fn call(client: &Client, endpoint: &str, ns: &str, action: &str, inner: &str) -> Result<String> {
    let endpoint = safe_http_url(endpoint)?;
    let envelope = format!(
        r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:tds="{DEVICE_NS}" xmlns:trt="{MEDIA_NS}" xmlns:tptz="{PTZ_NS}" xmlns:tt="http://www.onvif.org/ver10/schema" xmlns:wsse="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd" xmlns:wsu="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd">{inner}</s:Envelope>"#
    );
    let response = client
        .post(endpoint)
        .header(
            "Content-Type",
            format!("application/soap+xml; charset=utf-8; action=\"{ns}/{action}\""),
        )
        .body(envelope)
        .send()
        .context("ONVIF request failed")?;
    if !response.status().is_success() {
        bail!(
            "ONVIF request failed with HTTP {}",
            response.status().as_u16()
        );
    }
    use std::io::Read;
    let mut xml = String::new();
    const LIMIT: u64 = 4 * 1024 * 1024;
    response
        .take(LIMIT + 1)
        .read_to_string(&mut xml)
        .context("read ONVIF response")?;
    anyhow::ensure!(xml.len() as u64 <= LIMIT, "ONVIF response exceeds 4 MiB");
    parse_response(xml, action)
}

fn parse_response(text: String, action: &str) -> Result<String> {
    let doc = Document::parse(&text).context("invalid ONVIF response XML")?;
    if let Some(fault) = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "Fault")
    {
        let reason = fault
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "Text")
            .and_then(|n| n.text())
            .unwrap_or("camera returned SOAP fault");
        bail!(
            "ONVIF {action} failed: {}",
            reason.chars().take(180).collect::<String>()
        );
    }
    Ok(text)
}

fn wsse(user: &str, password: &str, body: &str) -> String {
    if user.is_empty() {
        return format!("<s:Header/><s:Body>{body}</s:Body>");
    }
    let nonce = Uuid::new_v4().as_bytes().to_vec();
    let created = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut hash = Sha1::new();
    hash.update(&nonce);
    hash.update(created.as_bytes());
    hash.update(password.as_bytes());
    let digest = STANDARD.encode(hash.finalize());
    let nonce = STANDARD.encode(nonce);
    format!(
        "<s:Header><wsse:Security s:mustUnderstand=\"1\"><wsse:UsernameToken><wsse:Username>{}</wsse:Username><wsse:Password Type=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest\">{digest}</wsse:Password><wsse:Nonce EncodingType=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary\">{nonce}</wsse:Nonce><wsu:Created>{created}</wsu:Created></wsse:UsernameToken></wsse:Security></s:Header><s:Body>{body}</s:Body>",
        xml_escape(user)
    )
}

fn service_xaddr(doc: &Document<'_>, name: &str) -> Option<String> {
    doc.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == name)
        .and_then(|n| {
            n.descendants()
                .find(|c| c.is_element() && c.tag_name().name() == "XAddr")
        })
        .and_then(|n| n.text())
        .map(str::to_owned)
}

fn safe_http_url(input: &str) -> Result<String> {
    let parsed = reqwest::Url::parse(input).context("invalid camera service URL")?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        bail!("camera service URL must be HTTP or HTTPS without embedded credentials");
    }
    Ok(parsed.to_string())
}
fn validate_stream_url(uri: &str, device: &str) -> Result<String> {
    let stream = reqwest::Url::parse(uri).context("invalid camera stream URI")?;
    let device = reqwest::Url::parse(device)?;
    if !matches!(stream.scheme(), "rtsp" | "rtsps" | "http" | "https")
        || stream.host_str() != device.host_str()
        || stream.username() != ""
        || stream.password().is_some()
    {
        bail!("camera returned unsafe or cross-host stream URI");
    }
    Ok(stream.to_string())
}
fn same_host_url(candidate: &str, device: &str) -> Result<String> {
    let candidate = safe_http_url(candidate)?;
    let candidate_host = reqwest::Url::parse(&candidate)?;
    let device_host = reqwest::Url::parse(device)?;
    if candidate_host.host_str() != device_host.host_str() {
        bail!("camera returned cross-host service URL");
    }
    Ok(candidate)
}
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    fn discovery_probe_has_valid_message_id_and_to() {
        let id = Uuid::new_v4();
        let probe = discovery_probe(id);
        let xml = Document::parse(&probe).unwrap();
        assert_eq!(
            xml.descendants()
                .find(|n| n.has_tag_name("To"))
                .unwrap()
                .text(),
            Some("urn:schemas-xmlsoap-org:ws:2005:04:discovery")
        );
        assert_eq!(
            xml.descendants()
                .find(|n| n.has_tag_name("MessageID"))
                .unwrap()
                .text(),
            Some(format!("urn:uuid:{id}").as_str())
        );
    }

    #[rstest]
    #[case("rtsp://evil.test/live", "http://camera.test/onvif")]
    #[case("rtsp://user:pass@camera.test/live", "http://camera.test/onvif")]
    fn rejects_unsafe_stream_urls(#[case] uri: &str, #[case] device: &str) {
        assert!(validate_stream_url(uri, device).is_err());
    }

    #[rstest]
    #[case("http://user:pass@camera.test/onvif")]
    #[case("ftp://camera.test/onvif")]
    fn rejects_unsafe_service_urls(#[case] url: &str) {
        assert!(safe_http_url(url).is_err());
    }

    #[rstest]
    fn escapes_xml_credentials() {
        assert_eq!(xml_escape("a&<b"), "a&amp;&lt;b");
    }

    #[rstest]
    fn anonymous_request_omits_wsse() {
        let xml = wsse("", "", "<trt:GetProfiles/>");
        assert!(xml.contains("<s:Header/>") && !xml.contains("UsernameToken"));
    }

    #[rstest]
    fn parses_mock_soap_response() {
        let response = "<s:Envelope xmlns:s=\"http://www.w3.org/2003/05/soap-envelope\"><s:Body><trt:GetProfilesResponse xmlns:trt=\"http://www.onvif.org/ver10/media/wsdl\"/></s:Body></s:Envelope>".to_string();
        let response = parse_response(response, "GetProfiles").unwrap();
        let xml = Document::parse(&response).unwrap();
        assert!(
            xml.descendants()
                .any(|node| node.has_tag_name("GetProfilesResponse"))
        );
    }

    #[rstest]
    fn reports_mock_soap_fault() {
        let response = "<s:Envelope xmlns:s=\"http://www.w3.org/2003/05/soap-envelope\"><s:Body><s:Fault><s:Reason><s:Text>not authorized</s:Text></s:Reason></s:Fault></s:Body></s:Envelope>".to_string();
        assert!(
            parse_response(response, "GetProfiles")
                .unwrap_err()
                .to_string()
                .contains("not authorized")
        );
    }
}
