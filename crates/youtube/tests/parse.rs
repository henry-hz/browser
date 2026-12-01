use serde_json::json;
use youtube::{Resolver, parse_channels_handle, parse_oembed, parse_videos_response};

#[test]
fn parses_data_api_video() {
    let v = json!({"items":[{"snippet":{"channelId":"UCxxxxxxxxxxxxxxxxxxxxxx","channelTitle":"Good"}}]});
    let info = parse_videos_response(&v).unwrap();
    assert_eq!(info.id.as_deref(), Some("UCxxxxxxxxxxxxxxxxxxxxxx"));
    assert_eq!(info.title.as_deref(), Some("Good"));
    assert!(parse_videos_response(&json!({"items":[]})).is_err(), "private/deleted video");
}

#[test]
fn parses_channel_handle() {
    let v = json!({"items":[{"snippet":{"customUrl":"@GoodChannel"}}]});
    assert_eq!(parse_channels_handle(&v).as_deref(), Some("@goodchannel"));
    assert_eq!(parse_channels_handle(&json!({"items":[]})), None);
}

#[test]
fn parses_oembed_author() {
    let v = json!({"author_url":"https://www.youtube.com/@KhanAcademy","author_name":"Khan Academy"});
    assert_eq!(parse_oembed(&v).unwrap().handle.as_deref(), Some("@khanacademy"));

    let v = json!({"author_url":"https://www.youtube.com/channel/UCxxxxxxxxxxxxxxxxxxxxxx"});
    assert_eq!(parse_oembed(&v).unwrap().id.as_deref(), Some("UCxxxxxxxxxxxxxxxxxxxxxx"));

    // A response that points somewhere else must not yield a channel.
    let v = json!({"author_url":"https://evil.example/@khanacademy"});
    assert!(parse_oembed(&v).is_err());
    assert!(parse_oembed(&json!({})).is_err());
}

#[test]
fn rejects_invalid_ids_without_network() {
    let r = Resolver::new(None);
    assert!(r.resolve("../../etc").is_err());
    assert!(r.resolve("short").is_err());
    assert!(r.cached("dQw4w9WgXcQ").is_none());
}
