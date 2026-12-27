//! **Another Jellyfin client controls this one**: the server's side of it, over one WebSocket.
//!
//! The server only passes commands on. It lists this television for the other clients of the same
//! user while two things hold: a socket opened with this sign-in's token is up, and the client has
//! said over HTTP that it takes media commands. The second is kept in the server's memory only, so
//! it is said again after every open, and every so often while the socket stands ([`REGISTER_EVERY`]).
//!
//! **A socket that looks open may be dead.** The server asks for a sign of life every so many
//! seconds (`ForceKeepAlive`). A client that misses it is taken off the list without a word: its
//! socket stays open and what is sent to it is lost. The server answers each `KeepAlive`, so an
//! answer that has not come by the time the next one is due ends the connection here
//! ([`KeepAlive`]).
//!
//! The messages are the ones measured on Jellyfin 12.4; [`parse`] reads them. What this app does
//! not carry out is logged by the command's name alone: the rest of a message can hold titles,
//! texts and user names.
use crate::catalog::Client;
use nj_net::net::ws::{still_wanted, Event, WebSocket};
use serde::Deserialize;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

/// What another client can ask of the playback on this television.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Pause,
    Resume,
    Toggle,
    Stop,
    Next,
    Previous,
    Rewind,
    FastForward,
    /// To this position, in nanoseconds.
    Seek(i64),
    /// The track with this app's id for it ([`super::ids::track_id`]).
    Audio(i64),
    /// The same for subtitles; 0 turns them off.
    Subtitle(i64),
}

/// The general commands this app carries out. Pause, seek and their like are no general commands:
/// every client that takes media control is sent them.
const SUPPORTED_COMMANDS: [&str; 2] = ["SetAudioStreamIndex", "SetSubtitleStreamIndex"];

/// The body of `POST /Sessions/Capabilities/Full`: what this app can be asked to do, and no more.
/// The list of media types it can be told to start is empty, because it is not.
fn capabilities() -> serde_json::Value {
    serde_json::json!({
        "PlayableMediaTypes": [],
        "SupportedCommands": SUPPORTED_COMMANDS,
        "SupportsMediaControl": true,
        "SupportsPersistentIdentifier": true,
    })
}

/// How often the registration is repeated while the connection stands. Other clients may list only
/// the devices that were active of late: Streamyfin asks the server for those of the last 6 minutes.
/// To the server neither the answered `KeepAlive`s nor reading the library is activity, but a
/// registration is. It also brings back one that the server has lost.
const REGISTER_EVERY: Duration = Duration::from_secs(4 * 60);

/// Hold one connection: open it, register, and hand on commands until the other end of `stop` is
/// dropped (`Ok`) or the connection ends (`Err`, why, for the event log). Blocks for as long as
/// that takes. `up` is told once the server lists this television.
pub(crate) fn serve(client: &Client, stop: &UnixStream, up: impl FnOnce(), command: impl FnMut(Command)) -> Result<(), String> {
    serve_registering(REGISTER_EVERY, client, stop, up, command)
}

/// [`serve`] with [`REGISTER_EVERY`] as an argument, which a test cannot wait out.
pub(crate) fn serve_registering(every: Duration, client: &Client, stop: &UnixStream, up: impl FnOnce(), mut command: impl FnMut(Command)) -> Result<(), String> {
    let jf = client.jf().ok_or("not a Jellyfin server")?;
    let (origin, auth) = (client.origin(), jf.auth_header());
    // The socket does not go through `crate::http`, which asks this for every other request.
    if !crate::http::credential_transport_allowed(origin, &origin.api("/socket"), &[&auth]) {
        return Err("this connection may not carry a sign-in".into());
    }
    let mut socket = WebSocket::connect(&format!("{}/socket", origin.server_url()), &[auth], stop)?;
    let register = || still_wanted(stop).and_then(|()| match jf.post_ok("/Sessions/Capabilities/Full", Some(&capabilities())) {
        true => Ok(Instant::now() + every),
        false => Err("the server did not take the registration".into()),
    });
    let mut register_at = match register() {
        Ok(next) => next,
        Err(why) => {
            socket.close();
            return Err(why);
        }
    };
    up();
    let mut alive = KeepAlive::default();
    loop {
        match socket.next(Some(alive.due.map_or(register_at, |due| due.min(register_at))), stop)? {
            Event::Stopped => {
                socket.close();
                return Ok(());
            }
            Event::Late => {}
            Event::Text(text) => match parse(&text) {
                Message::ForceKeepAlive(within) => alive.asked(within, Instant::now()),
                Message::KeepAlive => alive.answered(),
                Message::Command(asked) => command(asked),
                Message::NotCarriedOut(name) => nj_base::eventlog::log(&format!("remote control: {name} is not carried out")),
                Message::Notice => {}
            },
        }
        if alive.step(Instant::now())? {
            socket.send_text(r#"{"MessageType":"KeepAlive"}"#)?;
        }
        if Instant::now() >= register_at {
            register_at = register()?;
        }
    }
}

/// When to give the next sign of life, and whether the last one was answered.
#[derive(Default)]
struct KeepAlive {
    every: Duration,
    /// `None` until the server has asked.
    due: Option<Instant>,
    unanswered: bool,
}

impl KeepAlive {
    /// The server wants to hear from this client within `within`: now, and then twice as often.
    fn asked(&mut self, within: Duration, now: Instant) {
        *self = Self { every: within / 2, due: Some(now), unanswered: false };
    }

    fn answered(&mut self) {
        self.unanswered = false;
    }

    /// Is a sign of life to be sent now? An `Err` when the last one got no answer.
    fn step(&mut self, now: Instant) -> Result<bool, String> {
        if self.due.is_none_or(|due| now < due) {
            return Ok(false);
        }
        if self.unanswered {
            return Err("the server stopped answering".into());
        }
        self.unanswered = true;
        self.due = Some(now + self.every);
        Ok(true)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Message {
    ForceKeepAlive(Duration),
    KeepAlive,
    Command(Command),
    /// A command this app does not carry out, by its name.
    NotCarriedOut(String),
    /// Something that asks nothing of this client, such as news of the library.
    Notice,
}

fn parse(text: &str) -> Message {
    /// The kind alone: a notice's `Data` can list a whole library, and is skipped here, not kept.
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Kind {
        #[serde(default)]
        message_type: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Body<T> {
        data: T,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Playstate {
        command: String,
        #[serde(default)]
        seek_position_ticks: Option<i64>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct General {
        name: String,
        #[serde(default)]
        arguments: serde_json::Value,
    }
    fn data<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
        serde_json::from_str::<Body<T>>(text).ok().map(|body| body.data)
    }

    let Ok(Kind { message_type }) = serde_json::from_str(text) else { return Message::Notice };
    let (name, command) = match message_type.as_str() {
        // Every version of the server that was looked at says 60.
        "ForceKeepAlive" => return Message::ForceKeepAlive(Duration::from_secs(data::<u64>(text).unwrap_or(60).max(2))),
        "KeepAlive" => return Message::KeepAlive,
        "Playstate" => {
            let Some(Playstate { command, seek_position_ticks }) = data(text) else { return not_carried_out(&message_type) };
            let asked = match command.as_str() {
                "Pause" => Some(Command::Pause),
                "Unpause" => Some(Command::Resume),
                "PlayPause" => Some(Command::Toggle),
                "Stop" => Some(Command::Stop),
                "NextTrack" => Some(Command::Next),
                "PreviousTrack" => Some(Command::Previous),
                "Rewind" => Some(Command::Rewind),
                "FastForward" => Some(Command::FastForward),
                "Seek" => seek_position_ticks.map(|ticks| Command::Seek(super::ticks::to_ns(ticks))),
                _ => None,
            };
            (command, asked)
        }
        "GeneralCommand" => {
            let Some(General { name, arguments }) = data(text) else { return not_carried_out(&message_type) };
            // The server sends every argument as a string.
            let track = || {
                let index = &arguments["Index"];
                index.as_i64().or_else(|| index.as_str()?.trim().parse().ok()).map(super::ids::track_id)
            };
            let asked = match name.as_str() {
                "SetAudioStreamIndex" => track().map(Command::Audio),
                "SetSubtitleStreamIndex" => track().map(Command::Subtitle),
                _ => None,
            };
            (name, asked)
        }
        "Play" => (message_type, None),
        _ => return Message::Notice,
    };
    command.map_or_else(|| not_carried_out(&name), Message::Command)
}

/// The names of commands are words. Anything else is not one, and does not belong in the log.
fn not_carried_out(name: &str) -> Message {
    let is_word = (1..=40).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphabetic());
    Message::NotCarriedOut(if is_word { name } else { "a command without a name" }.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playstate(rest: &str) -> String {
        format!(r#"{{"MessageId":"3d87ff794e014f46a385a84a9aa766b0","Data":{{{rest},"ControllingUserId":"00000000000000000000000000000001"}},"MessageType":"Playstate"}}"#)
    }

    fn general(name: &str, arguments: &str) -> String {
        format!(r#"{{"MessageId":"3d87ff794e014f46a385a84a9aa766b0","Data":{{"Name":"{name}","ControllingUserId":"00000000000000000000000000000001","Arguments":{{{arguments}}}}},"MessageType":"GeneralCommand"}}"#)
    }

    fn ignored(name: &str) -> Message {
        Message::NotCarriedOut(name.into())
    }

    /// Every kind of message a Jellyfin 12.4 sent a controlled client, in its own spelling and field
    /// order, with invented ids.
    #[test]
    fn every_message_the_server_sends() {
        for (command, asked) in [
            ("Pause", Command::Pause),
            ("Unpause", Command::Resume),
            ("PlayPause", Command::Toggle),
            ("Stop", Command::Stop),
            ("NextTrack", Command::Next),
            ("PreviousTrack", Command::Previous),
            ("Rewind", Command::Rewind),
            ("FastForward", Command::FastForward),
        ] {
            assert_eq!(parse(&playstate(&format!(r#""Command":"{command}""#))), Message::Command(asked), "{command}");
        }
        assert_eq!(parse(&playstate(r#""Command":"Seek","SeekPositionTicks":600000000"#)), Message::Command(Command::Seek(60_000_000_000)));
        // stream 2 is this app's track 3, and -1, no stream, its track 0
        assert_eq!(parse(&general("SetAudioStreamIndex", r#""Index":"2""#)), Message::Command(Command::Audio(3)));
        assert_eq!(parse(&general("SetSubtitleStreamIndex", r#""Index":"0""#)), Message::Command(Command::Subtitle(1)));
        assert_eq!(parse(&general("SetSubtitleStreamIndex", r#""Index":"-1""#)), Message::Command(Command::Subtitle(0)));

        assert_eq!(parse(r#"{"MessageId":"3516e03cfbaa49878c00d9933adcca85","Data":60,"MessageType":"ForceKeepAlive"}"#), Message::ForceKeepAlive(Duration::from_secs(60)));
        assert_eq!(parse(r#"{"MessageId":"44374c0d36364e14afd0b53a38874318","MessageType":"KeepAlive"}"#), Message::KeepAlive);

        assert_eq!(parse(r#"{"MessageId":"c2","Data":{"ItemIds":["000000000000000000000000000000a1"],"StartPositionTicks":300000000,"PlayCommand":"PlayNow","ControllingUserId":"00000000000000000000000000000001","SubtitleStreamIndex":0,"AudioStreamIndex":2,"StartIndex":0},"MessageType":"Play"}"#), ignored("Play"));
        assert_eq!(parse(&general("SetVolume", r#""Volume":"35""#)), ignored("SetVolume"));
        assert_eq!(parse(&general("ToggleMute", "")), ignored("ToggleMute"));
        assert_eq!(parse(&general("GoHome", "")), ignored("GoHome"));
        assert_eq!(parse(&general("DisplayMessage", r#""Header":"Hi","Text":"hello","TimeoutMs":"5000""#)), ignored("DisplayMessage"));

        for notice in [
            r#"{"MessageId":"a1","Data":{"FoldersAddedTo":["000000000000000000000000000000a1"],"ItemsAdded":[],"IsEmpty":false},"MessageType":"LibraryChanged"}"#,
            r#"{"MessageId":"a2","Data":{"UserId":"00000000000000000000000000000001","UserDataList":[]},"MessageType":"UserDataChanged"}"#,
            r#"{"MessageId":"a3","Data":{"Name":"member","Id":"00000000000000000000000000000001"},"MessageType":"UserUpdated"}"#,
            r#"{"MessageId":"a4","Data":[{"PlayState":{"CanSeek":false}}],"MessageType":"Sessions"}"#,
            r#"{"MessageId":"a5","Data":"","MessageType":"ServerShuttingDown"}"#,
        ] {
            assert_eq!(parse(notice), Message::Notice, "{notice}");
        }
    }

    #[test]
    fn a_message_out_of_shape_asks_nothing_and_quotes_nothing() {
        assert_eq!(parse(&playstate(r#""Command":"Seek""#)), ignored("Seek"), "nowhere to go");
        assert_eq!(parse(&general("SetAudioStreamIndex", "")), ignored("SetAudioStreamIndex"), "no track named");
        assert_eq!(parse(&general("SetAudioStreamIndex", r#""Index":"two""#)), ignored("SetAudioStreamIndex"));
        assert_eq!(parse(r#"{"MessageType":"Playstate"}"#), ignored("Playstate"));
        assert_eq!(parse(&general("The Name of a Film (2001)", "")), ignored("a command without a name"));
        for nothing in ["", "[]", "{}", "42"] {
            assert_eq!(parse(nothing), Message::Notice, "{nothing}");
        }
    }

    #[test]
    fn only_what_is_carried_out_is_registered() {
        let said = capabilities();
        assert_eq!(said["PlayableMediaTypes"], serde_json::json!([]));
        assert_eq!(said["SupportsMediaControl"], true);
        for name in said["SupportedCommands"].as_array().unwrap() {
            assert!(matches!(parse(&general(name.as_str().unwrap(), r#""Index":"1""#)), Message::Command(_)), "{name}");
        }
    }

    #[test]
    fn a_sign_of_life_at_once_and_at_half_the_servers_time() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut alive = KeepAlive::default();
        assert_eq!(alive.step(t + s(1000)), Ok(false), "nobody asked");
        alive.asked(s(60), t);
        assert_eq!((alive.step(t), alive.due), (Ok(true), Some(t + s(30))));
        alive.answered();
        assert_eq!(alive.step(t + s(29)), Ok(false));
        assert_eq!(alive.step(t + s(30)), Ok(true));
        alive.answered();
        assert_eq!(alive.step(t + s(60)), Ok(true));
    }

    #[test]
    fn a_server_that_does_not_answer_until_the_next_one_is_due_is_gone() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut alive = KeepAlive::default();
        alive.asked(s(60), t);
        assert_eq!(alive.step(t), Ok(true));
        assert_eq!(alive.step(t + s(29)), Ok(false), "there is time yet");
        assert!(alive.step(t + s(30)).is_err());
        // a server that asks again is there, and has not heard the last one
        alive.asked(s(60), t + s(30));
        assert_eq!(alive.step(t + s(30)), Ok(true));
    }
}
