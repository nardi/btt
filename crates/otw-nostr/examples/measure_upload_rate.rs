//! Measures how many events relays accept from one address.
//!
//! Run it with the relay addresses as arguments:
//!
//! ```text
//! cargo run -p otw-nostr --example measure_upload_rate -- wss://relay.example
//! ```
//!
//! The program writes events of a new random space to each relay for some minutes. Then it asks the
//! relay to delete these events, and it reports how many events the relay still returns. A relay
//! can ignore a deletion request, so run the program only if the events can stay on the relay.

use std::{
    net::TcpStream,
    thread,
    time::{Duration, Instant},
};

use otw::{Blob, Sequence, SlotId, SpaceSecret, TransportCommand, TransportEvent};
use otw_nostr::RelayConnection;
use serde_json::Value;
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

/// How long the program uploads to each relay.
const MEASUREMENT_TIME: Duration = Duration::from_mins(3);

/// The highest number of events that the program uploads to each relay.
const EVENT_LIMIT: u64 = 400;

/// The time between two uploads.
const UPLOAD_INTERVAL: Duration = Duration::from_millis(200);

/// The time between a refused upload and the next one.
const REFUSAL_PAUSE: Duration = Duration::from_secs(10);

/// The number of refusals in a sequence after which the program stops the uploads.
const REFUSAL_LIMIT: u32 = 6;

/// The number of bytes in each blob, which is similar to a small record.
const BLOB_SIZE: usize = 1024;

/// The time between two deletion requests.
const DELETION_INTERVAL: Duration = Duration::from_secs(1);

/// The time before the program sends a failed deletion request again.
const DELETION_RETRY_PAUSE: Duration = Duration::from_mins(1);

/// How many times the program sends one deletion request.
const DELETION_ATTEMPTS: u32 = 5;

/// The number of failed deletion requests in a sequence after which the program stops the
/// deletion.
const DELETION_FAILURE_LIMIT: u32 = 3;

/// The longest time to wait for a message from a relay.
const ANSWER_TIME_LIMIT: Duration = Duration::from_secs(20);

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// Creates a blob with random content. It starts with the version of the blob format, the slot and
/// the sequence, because a [`RelayConnection`] ignores a received event without them.
fn create_blob(slot: SlotId, sequence: Sequence) -> Blob {
    let mut bytes = vec![0; BLOB_SIZE];
    getrandom::fill(&mut bytes).expect("the operating system has a random source");
    bytes[0] = 1;
    bytes[1..9].copy_from_slice(&slot.0.to_be_bytes());
    bytes[9..17].copy_from_slice(&sequence.0.to_be_bytes());
    Blob(bytes)
}

/// The answer of a relay to an event.
struct Answer {
    message: String,
    is_accepted: bool,
    reason: String,
}

/// Opens a connection that stops a read after [`ANSWER_TIME_LIMIT`].
fn open_socket(address: &str) -> Result<Socket, tungstenite::Error> {
    let (socket, _) = tungstenite::connect(address)?;
    match socket.get_ref() {
        MaybeTlsStream::Plain(stream) => stream.set_read_timeout(Some(ANSWER_TIME_LIMIT))?,
        MaybeTlsStream::Rustls(stream) => {
            stream.sock.set_read_timeout(Some(ANSWER_TIME_LIMIT))?;
        }
        _ => {}
    }
    Ok(socket)
}

/// Returns the next text message as its parts. Prints each notice of the relay.
fn read_message(socket: &mut Socket) -> Result<(String, Vec<Value>), tungstenite::Error> {
    loop {
        let Message::Text(message) = socket.read()? else {
            continue;
        };
        let Ok(parts) = serde_json::from_str::<Vec<Value>>(&message) else {
            continue;
        };
        if parts.first().and_then(Value::as_str) == Some("NOTICE") {
            println!("  notice: {message}");
        }
        return Ok((message.as_str().to_owned(), parts));
    }
}

/// Sends an event message and returns the answer of the relay to it.
fn send_event(socket: &mut Socket, event: &str) -> Result<Answer, tungstenite::Error> {
    socket.send(Message::text(event))?;
    loop {
        let (message, parts) = read_message(socket)?;
        if parts.first().and_then(Value::as_str) == Some("OK") {
            return Ok(Answer {
                message,
                is_accepted: parts.get(2).and_then(Value::as_bool).unwrap_or(false),
                reason: parts
                    .get(3)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
    }
}

/// Uploads events until the time, the number of events or the number of refusals reaches its
/// limit, and prints what the relay accepted. Records each sent event in `sent`.
fn upload_events(
    address: &str,
    secret: &SpaceSecret,
    sent: &mut Vec<(SlotId, Sequence)>,
) -> Result<(), tungstenite::Error> {
    let mut socket = open_socket(address)?;
    let mut connection = RelayConnection::default();
    connection.add_signing_key(secret.derive_signing_key());
    let space = secret.derive_space_id();
    let start = Instant::now();
    let mut accepted_per_minute = vec![0_u32];
    let mut accepted_count = 0;
    let mut refusals_in_sequence = 0;
    let mut first_refusal = None;
    let mut failure = None;
    for number in 0..EVENT_LIMIT {
        if start.elapsed() >= MEASUREMENT_TIME || refusals_in_sequence >= REFUSAL_LIMIT {
            break;
        }
        let slot = SlotId(number);
        let sequence = Sequence(
            std::time::UNIX_EPOCH
                .elapsed()
                .map_or(0, |elapsed| elapsed.as_secs()),
        );
        let command = TransportCommand::Publish {
            space,
            slot,
            sequence,
            blob: create_blob(slot, sequence),
        };
        let mut answer = None;
        for event in connection.send_command(command).messages {
            sent.push((slot, sequence));
            match send_event(&mut socket, &event) {
                Ok(received) => answer = Some(received),
                Err(error) => failure = Some(error),
            }
        }
        let Some(answer) = answer else {
            break;
        };
        let minute = usize::try_from(start.elapsed().as_secs() / 60).unwrap_or(usize::MAX);
        accepted_per_minute.resize(minute + 1, 0);
        let events = connection.receive_message(&answer.message).events;
        if matches!(events[..], [TransportEvent::Stored { .. }]) {
            accepted_per_minute[minute] += 1;
            accepted_count += 1;
        }
        if answer.is_accepted {
            refusals_in_sequence = 0;
            thread::sleep(UPLOAD_INTERVAL);
        } else {
            refusals_in_sequence += 1;
            first_refusal.get_or_insert((accepted_count, answer.reason));
            thread::sleep(REFUSAL_PAUSE);
        }
    }
    println!(
        "  accepted {accepted_count} of {} events in {} s",
        sent.len(),
        start.elapsed().as_secs()
    );
    println!("  accepted in each minute: {accepted_per_minute:?}");
    match first_refusal {
        Some((count, reason)) => println!("  first refusal after {count} events: {reason}"),
        None => println!("  no refusal"),
    }
    failure.map_or(Ok(()), Err)
}

/// Downloads all events of the space, and creates a deletion request for each sent event that the
/// relay returns.
fn create_deletion_requests(
    address: &str,
    secret: &SpaceSecret,
    sent: &[(SlotId, Sequence)],
) -> Result<Vec<String>, tungstenite::Error> {
    let space = secret.derive_space_id();
    let mut connection = RelayConnection::default();
    connection.add_signing_key(secret.derive_signing_key());
    let mut socket = open_socket(address)?;
    let subscription = TransportCommand::Subscribe {
        spaces: vec![space],
    };
    for request in connection.send_command(subscription).messages {
        socket.send(Message::text(request))?;
    }
    let mut is_complete = false;
    while !is_complete {
        let (message, _) = read_message(&mut socket)?;
        let output = connection.receive_message(&message);
        for request in output.messages {
            socket.send(Message::text(request))?;
        }
        is_complete = output
            .events
            .iter()
            .any(|event| matches!(event, TransportEvent::CaughtUp { .. }));
    }
    // The connection creates a request only for an event that it received.
    Ok(sent
        .iter()
        .flat_map(|&(slot, sequence)| {
            let removal = TransportCommand::Remove {
                space,
                slot,
                sequence,
            };
            connection.send_command(removal).messages
        })
        .collect())
}

/// Calls [`create_deletion_requests`] again after a failure, because a relay can refuse connections
/// for some time.
fn retry_deletion_requests(
    address: &str,
    secret: &SpaceSecret,
    sent: &[(SlotId, Sequence)],
) -> Result<Vec<String>, tungstenite::Error> {
    for _ in 1..DELETION_ATTEMPTS {
        match create_deletion_requests(address, secret, sent) {
            Ok(requests) => return Ok(requests),
            Err(error) => println!("  failed download: {error}"),
        }
        thread::sleep(DELETION_RETRY_PAUSE);
    }
    create_deletion_requests(address, secret, sent)
}

/// Sends a deletion request until the relay accepts it. Opens a new connection after a failure,
/// because a relay can close a connection that waits or that it refused.
fn send_deletion_request(address: &str, socket: &mut Option<Socket>, request: &str) -> bool {
    for attempt in 0..DELETION_ATTEMPTS {
        if attempt > 0 {
            *socket = None;
            thread::sleep(DELETION_RETRY_PAUSE);
        }
        if socket.is_none() {
            *socket = open_socket(address).ok();
        }
        let Some(open) = socket else {
            continue;
        };
        match send_event(open, request) {
            Ok(answer) if answer.is_accepted => return true,
            Ok(answer) => println!("  refused deletion: {}", answer.reason),
            Err(error) => println!("  failed deletion: {error}"),
        }
    }
    false
}

/// Asks the relay to delete the sent events, and prints how many of them it still returns.
fn delete_events(
    address: &str,
    secret: &SpaceSecret,
    sent: &[(SlotId, Sequence)],
) -> Result<(), tungstenite::Error> {
    let requests = retry_deletion_requests(address, secret, sent)?;
    let count = requests.len();
    println!("  asking the relay to delete {count} events");
    let mut socket = None;
    let mut accepted_count = 0;
    let mut failures_in_sequence = 0;
    for request in requests {
        if send_deletion_request(address, &mut socket, &request) {
            accepted_count += 1;
            failures_in_sequence = 0;
        } else {
            failures_in_sequence += 1;
        }
        if failures_in_sequence >= DELETION_FAILURE_LIMIT {
            println!("  the deletion stopped after {failures_in_sequence} failed requests");
            break;
        }
        thread::sleep(DELETION_INTERVAL);
    }
    println!("  the relay accepted {accepted_count} of {count} deletion requests");
    let remaining = retry_deletion_requests(address, secret, sent)?.len();
    println!("  the relay still returns {remaining} events");
    Ok(())
}

fn measure(address: &str) -> Result<(), tungstenite::Error> {
    let mut secret = [0; 32];
    getrandom::fill(&mut secret).expect("the operating system has a random source");
    let secret = SpaceSecret::from_bytes(secret);
    let mut sent = Vec::new();
    // The events are deleted also if the uploads end with an error.
    let uploaded = upload_events(address, &secret, &mut sent);
    delete_events(address, &secret, &sent)?;
    uploaded
}

fn main() {
    let addresses: Vec<String> = std::env::args().skip(1).collect();
    if addresses.is_empty() {
        println!("Usage: measure_upload_rate <relay address>...");
    }
    for address in addresses {
        println!("{address}");
        if let Err(error) = measure(&address) {
            println!("  failed: {error}");
        }
    }
}
