//! The one case every loopback stand-in with a thread per connection meets
//! (issue #4226): a client that is late holds no other client.

#![cfg(unix)]

use super::wait::CEILING;
use std::io::{Read, Write};
use std::net::TcpStream;

/// A first client connects and sends nothing. A second is answered, and only
/// then does the first send its request, and it is answered too. A stand-in
/// that serves one connection at a time leaves the second waiting until it
/// gives the first one up. The order of the steps is the case: no sleep and
/// no clock.
///
/// `base` is the stand-in's `http://` address and `bearer` a token it answers
/// `GET /api/oauth/profile` for.
pub fn assert_answers_past_a_late_client(base: &str, bearer: &str) {
    let addr = base.strip_prefix("http://").unwrap();
    let connect = || {
        let stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(CEILING)).unwrap();
        stream
    };
    let ask = |client: &str, mut stream: TcpStream| {
        let request = format!(
            "GET /api/oauth/profile HTTP/1.1\r\nHost: {addr}\r\n\
             Authorization: Bearer {bearer}\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .unwrap_or_else(|e| panic!("{client}: writing the request: {e}"));
        let mut answer = String::new();
        stream
            .read_to_string(&mut answer)
            .unwrap_or_else(|e| panic!("{client}: reading the answer: {e}"));
        assert!(answer.starts_with("HTTP/1.1 200 "), "{client}: {answer:?}");
    };
    let late = connect();
    ask("second client", connect());
    ask("late client", late);
}
