use tokio::{
    io::DuplexStream,
    net::TcpListener,
    sync::mpsc::{UnboundedReceiver, unbounded_channel},
};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::{stand_in::*, *};
use crate::audio::FRAME;

type Caller = WebSocketStream<DuplexStream>;

const LONG: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Tickets {
    given: u32,
    refuse: Option<Refusal>,
}

/// A stream whose microphone is on.
struct Rig {
    dictation: Dictation,
    calls: UnboundedReceiver<DuplexStream>,
    states: UnboundedReceiver<TranscriberState>,
    tickets: Arc<Mutex<Tickets>>,
}

impl Rig {
    fn new() -> Self {
        Self::with(Tickets::default())
    }

    fn with(tickets: Tickets) -> Self {
        let (dial, calls) = wire();
        let (tell, states) = unbounded_channel();
        let tickets = Arc::new(Mutex::new(tickets));
        let office = Arc::clone(&tickets);
        let ticket = move || -> BoxFuture<'static, Result<AudioTicket, Refusal>> {
            let mut office = office.lock().unwrap();
            office.given += 1;
            let answer = match office.refuse.clone() {
                Some(refusal) => Err(refusal),
                None => Ok(AudioTicket {
                    url: URL.into(),
                    token: format!("ticket {}", office.given),
                }),
            };
            Box::pin(async { answer })
        };
        let dictation = Dictation::start(dial, ticket, move |state| {
            let _ = tell.send(state);
        });
        dictation.set_open(true);
        Self {
            dictation,
            calls,
            states,
            tickets,
        }
    }

    fn given(&self) -> u32 {
        self.tickets.lock().unwrap().given
    }

    /// Speaks for 100 ms. The value tells one frame from another.
    fn say(&self, value: i16) {
        for _ in 0..10 {
            self.dictation.sink().push(&[value; FRAME]);
        }
    }

    async fn state(&mut self, wanted: TranscriberState) {
        let search = async {
            while let Some(state) = self.states.recv().await {
                if state == wanted {
                    return;
                }
            }
            panic!("it ended before {wanted:?}");
        };
        let found = timeout(LONG, search).await;
        found.unwrap_or_else(|_| panic!("never {wanted:?}"));
    }

    async fn ringing(&mut self) -> (Caller, String) {
        let call = timeout(LONG, self.calls.recv()).await.expect("no call");
        pick_up(call.unwrap()).await.expect("nobody there")
    }

    async fn connected(&mut self) -> Caller {
        let (mut line, _) = self.ringing().await;
        welcome(&mut line).await;
        self.state(TranscriberState::Ready).await;
        line
    }

    async fn no_call(&mut self) {
        let call = timeout(LONG, self.calls.recv()).await;
        // The other end is gone too once it is over.
        assert!(matches!(call, Err(_) | Ok(None)), "it called");
    }
}

/// What comes next but pings, or `None` if nothing does.
async fn next(line: &mut Caller) -> Option<Message> {
    let search = async {
        loop {
            match line.next().await {
                Some(Ok(Message::Ping(_))) => {}
                Some(Ok(message)) => return Some(message),
                _ => return None,
            }
        }
    };
    timeout(Duration::from_secs(60), search).await.ok()?
}

/// The value of the next frame, which has to have the format of 1.x.
async fn heard(line: &mut Caller) -> i16 {
    let Some(Message::Binary(frame)) = next(line).await else {
        panic!("no sound");
    };
    assert_eq!(frame.len(), 3_200, "100 ms at 16 kHz");
    let samples = frame.as_chunks::<2>().0;
    assert!(samples.iter().all(|sample| *sample == samples[0]));
    i16::from_le_bytes(samples[0])
}

async fn hang_up(mut line: Caller, code: u16) {
    let frame = CloseFrame {
        code: CloseCode::from(code),
        reason: "".into(),
    };
    line.close(Some(frame)).await.unwrap();
    // Until the other side has seen it.
    while let Some(Ok(_)) = line.next().await {}
}

#[tokio::test(start_paused = true)]
async fn the_ticket_goes_first_and_sound_waits_until_it_is_ready() {
    let mut rig = Rig::new();
    let (mut line, token) = rig.ringing().await;
    assert_eq!(token, "ticket 1");
    rig.say(1);
    assert_eq!(next(&mut line).await, None, "it isn't ready");
    // By now that attempt took too long. The next one hears what waited.
    drop(line);
    let mut line = rig.connected().await;
    rig.say(2);
    assert_eq!(heard(&mut line).await, 1);
    assert_eq!(heard(&mut line).await, 2);
}

#[tokio::test(start_paused = true)]
async fn three_samples_become_one() {
    let mut rig = Rig::new();
    let mut line = rig.connected().await;
    let frame: [i16; FRAME] = std::array::from_fn(|index| [100, 200, 600][index % 3]);
    for _ in 0..10 {
        rig.dictation.sink().push(&frame);
    }
    assert_eq!(heard(&mut line).await, 300);
}

#[tokio::test(start_paused = true)]
async fn only_two_seconds_wait_for_a_connection() {
    let mut rig = Rig::new();
    let (mut line, _) = rig.ringing().await;
    for value in 1..=25 {
        rig.say(value);
    }
    welcome(&mut line).await;
    for value in 6..=25 {
        assert_eq!(heard(&mut line).await, value);
    }
    assert_eq!(next(&mut line).await, None);
}

#[tokio::test(start_paused = true)]
async fn nothing_that_is_said_while_muted_is_ever_sent() {
    let mut rig = Rig::new();
    let mut line = rig.connected().await;
    // Half a frame, and then the button.
    for _ in 0..5 {
        rig.dictation.sink().push(&[1; FRAME]);
    }
    rig.dictation.set_open(false);
    rig.say(2);
    assert_eq!(next(&mut line).await, None);
    rig.dictation.set_open(true);
    rig.say(3);
    assert_eq!(heard(&mut line).await, 3);
}

#[tokio::test(start_paused = true)]
async fn muting_throws_away_what_waited_for_a_connection() {
    let mut rig = Rig::new();
    let (mut line, _) = rig.ringing().await;
    rig.say(1);
    rig.dictation.set_open(false);
    welcome(&mut line).await;
    assert_eq!(next(&mut line).await, None);
}

#[tokio::test(start_paused = true)]
async fn someone_who_is_muted_needs_no_connection() {
    let mut rig = Rig::new();
    // Before it could even ask for a ticket.
    rig.dictation.set_open(false);
    rig.say(1);
    rig.state(TranscriberState::Ready).await;
    rig.no_call().await;
    assert_eq!(rig.given(), 0);
}

#[tokio::test(start_paused = true)]
async fn dropping_it_stops_at_once_and_says_goodbye() {
    let mut rig = Rig::new();
    let mut line = rig.connected().await;
    let sink = rig.dictation.sink();
    rig.say(1);
    drop(rig.dictation);
    for _ in 0..10 {
        sink.push(&[2; FRAME]);
    }
    assert_eq!(next(&mut line).await, Some(Message::text(END)));
    assert!(matches!(next(&mut line).await, Some(Message::Close(_))));
}

#[tokio::test(start_paused = true)]
async fn a_new_connection_has_a_new_ticket_and_no_sound_twice() {
    let mut rig = Rig::new();
    let mut line = rig.connected().await;
    rig.say(1);
    rig.say(2);
    assert_eq!(heard(&mut line).await, 1);
    assert_eq!(heard(&mut line).await, 2);
    drop(line);
    rig.state(TranscriberState::Reconnecting).await;
    rig.say(3);
    let (mut line, token) = rig.ringing().await;
    assert_eq!(token, "ticket 2");
    welcome(&mut line).await;
    rig.say(4);
    assert_eq!(heard(&mut line).await, 3);
    assert_eq!(heard(&mut line).await, 4);
    assert_eq!(next(&mut line).await, None);
}

#[tokio::test(start_paused = true)]
async fn another_device_keeps_the_stream_until_the_microphone_is_turned_on() {
    let mut rig = Rig::new();
    let line = rig.connected().await;
    hang_up(line, 4410).await;
    let elsewhere = TranscriberState::Stopped(StoppedBecause::Elsewhere);
    rig.state(elsewhere).await;
    rig.say(1);
    rig.no_call().await;
    rig.dictation.set_open(false);
    rig.dictation.set_open(true);
    let mut line = rig.connected().await;
    assert_eq!(next(&mut line).await, None, "what was said before is gone");
}

#[tokio::test(start_paused = true)]
async fn a_transcript_that_ended_is_not_called_again() {
    let mut rig = Rig::new();
    let line = rig.connected().await;
    hang_up(line, 4411).await;
    rig.state(TranscriberState::Off).await;
    rig.dictation.set_open(false);
    rig.dictation.set_open(true);
    rig.dictation.again();
    rig.no_call().await;
}

#[tokio::test(start_paused = true)]
async fn without_a_model_it_stops_until_someone_asks() {
    let mut rig = Rig::new();
    let (line, _) = rig.ringing().await;
    hang_up(line, 4503).await;
    let no_model = TranscriberState::Stopped(StoppedBecause::NoModel);
    rig.state(no_model).await;
    rig.dictation.set_open(false);
    rig.dictation.set_open(true);
    rig.no_call().await;
    rig.dictation.again();
    rig.connected().await;
}

#[tokio::test(start_paused = true)]
async fn a_minute_of_silence_ends_the_connection_and_not_the_stream() {
    let mut rig = Rig::new();
    let mut line = rig.connected().await;
    rig.dictation.set_open(false);
    assert_eq!(next(&mut line).await, None);
    hang_up(line, 1000).await;
    rig.no_call().await;
    rig.dictation.set_open(true);
    rig.say(1);
    let mut line = rig.connected().await;
    assert_eq!(heard(&mut line).await, 1);
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_went_silent_is_replaced() {
    let mut rig = Rig::new();
    // It stays open, but nobody answers the pings.
    let _line = rig.connected().await;
    rig.state(TranscriberState::Reconnecting).await;
    rig.connected().await;
}

#[tokio::test(start_paused = true)]
async fn it_gives_up_after_eight_more_attempts() {
    let mut rig = Rig::new();
    rig.calls.close();
    let unreachable = TranscriberState::Stopped(StoppedBecause::Unreachable);
    rig.state(unreachable).await;
    assert_eq!(rig.given(), 9);
}

#[tokio::test(start_paused = true)]
async fn two_devices_that_take_turns_stop_sooner() {
    let mut rig = Rig::new();
    for _ in 0..5 {
        let (line, _) = rig.ringing().await;
        hang_up(line, 4429).await;
    }
    let elsewhere = TranscriberState::Stopped(StoppedBecause::Elsewhere);
    rig.state(elsewhere).await;
}

#[tokio::test(start_paused = true)]
async fn the_server_has_the_last_word_on_who_is_heard() {
    for (refusal, state) in [
        (Refusal::Forbidden, TranscriberState::KeptOut),
        (Refusal::Ended, TranscriberState::Off),
    ] {
        let mut rig = Rig::with(Tickets {
            refuse: Some(refusal),
            ..Tickets::default()
        });
        rig.state(state).await;
        rig.no_call().await;
        assert_eq!(rig.given(), 1);
    }
}

#[tokio::test]
async fn it_works_over_a_real_connection_too() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/transcribe/ws", listener.local_addr().unwrap());
    let ticket = move || -> BoxFuture<'static, Result<AudioTicket, Refusal>> {
        let (url, token) = (url.clone(), "ticket".to_owned());
        Box::pin(async { Ok(AudioTicket { url, token }) })
    };
    let dictation = Dictation::start(Arc::new(Direct), ticket, |_| {});
    dictation.set_open(true);
    let conversation = async {
        let (pipe, _) = listener.accept().await.unwrap();
        let (mut line, _) = pick_up(pipe).await.unwrap();
        for _ in 0..10 {
            dictation.sink().push(&[7; FRAME]);
        }
        welcome(&mut line).await;
        loop {
            if let Message::Binary(frame) = line.next().await.unwrap().unwrap() {
                return frame;
            }
        }
    };
    let frame = timeout(Duration::from_secs(20), conversation).await;
    assert_eq!(frame.unwrap()[..2], 7_i16.to_le_bytes());
}

#[test]
fn pauses_grow_to_half_a_minute() {
    for (failures, full) in [
        (1, 1_000),
        (2, 2_000),
        (5, 16_000),
        (6, 30_000),
        (40, 30_000),
    ] {
        let pause = pause(failures).as_millis();
        assert!((full / 2..full).contains(&pause), "{failures}: {pause}");
    }
}
