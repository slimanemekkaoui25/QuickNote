//! The way to an AI: a connection nobody else reads when it leaves this computer, given up as soon
//! as nobody waits for the answer, or when nothing comes through it for too long.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use ureq::http::{Request, Response};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, NextTimeout, TcpConnector, Transport,
};
use ureq::{Agent, Body, Error, Timeout};

/// Says that nobody waits for the answer any more.
pub type Stop = Arc<dyn Fn() -> bool + Send + Sync>;

/// How often that is looked at while nothing comes.
const GLANCE: Duration = Duration::from_millis(100);
/// How long to find the computer and to be let in.
const ENTRY: Duration = Duration::from_secs(20);

/// Why nothing, or no more, came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Stopped,
    Late,
    Unreached,
}

#[derive(Clone)]
pub struct Wire {
    pub stop: Stop,
    /// How long nothing may come.
    pub patience: Duration,
}

impl Wire {
    /// Asks, with that body if there is one. A refusal is an answer like another.
    pub fn ask(
        &self,
        address: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Response<Body>, Fault> {
        self.ask_through(Secure::default(), address, headers, body)
    }

    fn ask_through(
        &self,
        secure: Secure,
        address: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Response<Body>, Fault> {
        if (self.stop)() {
            return Err(Fault::Stopped);
        }
        let config = Agent::config_builder()
            .http_status_as_error(false)
            // A key only goes where it was told to.
            .max_redirects(0)
            .proxy(None)
            .timeout_resolve(Some(ENTRY.min(self.patience)))
            .timeout_connect(Some(ENTRY.min(self.patience)))
            .build();
        let connector = ().chain(TcpConnector::default()).chain(Watch(self.clone())).chain(secure);
        let agent = Agent::with_parts(config, connector, DefaultResolver::default());
        let method = if body.is_some() { "POST" } else { "GET" };
        let request = Request::builder().method(method).uri(address);
        let request = headers.iter().fold(request, |request, (name, value)| request.header(*name, *value));
        let answer = match body {
            Some(body) => {
                let request = request.header("Content-Type", "application/json");
                agent.run(request.body(body.to_string()).map_err(|_| Fault::Unreached)?)
            }
            None => agent.run(request.body(()).map_err(|_| Fault::Unreached)?),
        };
        answer.map_err(|error| self.fault(&error))
    }

    fn fault(&self, error: &Error) -> Fault {
        match error {
            _ if (self.stop)() => Fault::Stopped,
            // Never let in is never reached.
            Error::Timeout(Timeout::Resolve | Timeout::Connect) => Fault::Unreached,
            Error::Timeout(_) => Fault::Late,
            _ => Fault::Unreached,
        }
    }

    /// The same for what went wrong while the answer was being read.
    pub fn broken(&self, error: std::io::Error) -> Fault {
        self.fault(&Error::from(error))
    }
}

/// Looks, while it waits, whether the answer is still wanted.
struct Watch(Wire);

impl fmt::Debug for Watch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Watch")
    }
}

impl<In: Transport> Connector<In> for Watch {
    type Out = Watched<In>;

    fn connect(&self, _: &ConnectionDetails, under: Option<In>) -> Result<Option<Watched<In>>, Error> {
        Ok(under.map(|under| Watched { under, wire: Watch(self.0.clone()) }))
    }
}

#[derive(Debug)]
struct Watched<T> {
    under: T,
    wire: Watch,
}

impl<T: Transport> Transport for Watched<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.under.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        self.under.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let Wire { stop, patience } = &self.wire.0;
        let (begun, limit) = (Instant::now(), patience.min(&timeout.after));
        loop {
            let left = limit.saturating_sub(begun.elapsed());
            if stop() || left.is_zero() {
                // Which of the two is told apart above.
                return Err(Error::Timeout(match limit < patience {
                    true => timeout.reason,
                    false => Timeout::PerRead,
                }));
            }
            let glance = NextTimeout { after: left.min(GLANCE).into(), ..timeout };
            match self.under.await_input(glance) {
                Err(Error::Timeout(_)) => {}
                answer => return answer,
            }
        }
    }

    fn is_open(&mut self) -> bool {
        self.under.is_open()
    }
}

#[cfg(windows)]
use secure::Secure;

#[cfg(windows)]
mod secure {
    use std::fmt;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex, PoisonError};

    use native_tls::{Certificate, HandshakeError, TlsConnector, TlsStream};
    use ureq::Error;
    use ureq::unversioned::transport::{
        Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, Transport, TransportAdapter,
    };

    /// The secure connection of Windows, with the authorities Windows trusts.
    #[derive(Debug, Default)]
    pub struct Secure {
        /// One more authority, for the tests.
        pub trusted: Option<Vec<u8>>,
    }

    impl<In: Transport> Connector<In> for Secure {
        type Out = Either<In, Sealed>;

        fn connect(
            &self,
            details: &ConnectionDetails,
            under: Option<In>,
        ) -> Result<Option<Self::Out>, Error> {
            let Some(under) = under else { return Ok(None) };
            if !details.needs_tls() {
                return Ok(Some(Either::A(under)));
            }
            let other = |error: native_tls::Error| Error::Other(error.into());
            let mut connector = TlsConnector::builder();
            if let Some(trusted) = &self.trusted {
                connector.add_root_certificate(Certificate::from_der(trusted).map_err(other)?);
            }
            let connector = connector.build().map_err(other)?;
            let host = details.uri.host().unwrap_or_default().trim_matches(['[', ']']);
            let mut adapter = TransportAdapter::new(under.boxed(), details.current_time.clone());
            adapter.set_timeout(details.timeout);
            let said = Arc::new(Mutex::new(None));
            let under = Told { adapter, said: said.clone() };
            let stream = connector.connect(host, under).map_err(|error| match error {
                HandshakeError::Failure(error) => last(&said).unwrap_or_else(|| other(error)),
                HandshakeError::WouldBlock(_) => Error::ConnectionFailed,
            })?;
            let config = details.config;
            let buffers = LazyBuffers::new(config.input_buffer_size(), config.output_buffer_size());
            Ok(Some(Either::B(Sealed { buffers, stream, said })))
        }
    }

    type Said = Arc<Mutex<Option<Error>>>;

    fn last(said: &Said) -> Option<Error> {
        said.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// Keeps what went wrong under the secure connection, which only says that something did.
    struct Told {
        adapter: TransportAdapter,
        said: Said,
    }

    impl Told {
        fn keep(&self, error: std::io::Error) -> std::io::Error {
            *self.said.lock().unwrap_or_else(PoisonError::into_inner) = Some(error.into());
            std::io::Error::other("la connexion s'est arrêtée")
        }
    }

    impl Read for Told {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            self.adapter.read(into).map_err(|error| self.keep(error))
        }
    }

    impl Write for Told {
        fn write(&mut self, from: &[u8]) -> std::io::Result<usize> {
            self.adapter.write(from).map_err(|error| self.keep(error))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    pub struct Sealed {
        buffers: LazyBuffers,
        stream: TlsStream<Told>,
        said: Said,
    }

    impl fmt::Debug for Sealed {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("Sealed")
        }
    }

    impl Transport for Sealed {
        fn buffers(&mut self) -> &mut dyn Buffers {
            &mut self.buffers
        }

        fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
            self.stream.get_mut().adapter.set_timeout(timeout);
            let sent = self.stream.write_all(&self.buffers.output()[..amount]);
            sent.map_err(|error| last(&self.said).unwrap_or(error.into()))
        }

        fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
            self.stream.get_mut().adapter.set_timeout(timeout);
            let read = self.stream.read(self.buffers.input_append_buf());
            // What broke under it can pass for the end.
            let read = match last(&self.said) {
                Some(error) => return Err(error),
                None => read?,
            };
            self.buffers.input_appended(read);
            Ok(read > 0)
        }

        fn is_open(&mut self) -> bool {
            self.stream.get_mut().adapter.get_mut().is_open()
        }

        fn is_tls(&self) -> bool {
            true
        }
    }
}

/// Nothing here to be sure of who answers with yet: only what is on this computer is spoken to.
#[cfg(not(windows))]
#[derive(Debug, Default)]
struct Secure;

#[cfg(not(windows))]
impl<In: Transport> Connector<In> for Secure {
    type Out = In;

    fn connect(&self, details: &ConnectionDetails, under: Option<In>) -> Result<Option<In>, Error> {
        if details.needs_tls() { Err(Error::TlsRequired) } else { Ok(under) }
    }
}

/// The name of the computer in an address.
pub fn host(address: &str) -> String {
    let address: Option<ureq::http::Uri> = address.parse().ok();
    let host = address.as_ref().and_then(|address| address.host()).unwrap_or_default();
    host.trim_matches(['[', ']']).to_lowercase()
}

#[cfg(all(test, windows))]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    /// A secure computer that nobody vouches for, which counts what it is asked. It answers at once,
    /// or says nothing after its first word.
    fn stranger(silent: bool) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, asked) = (listener.local_addr().unwrap().port(), Arc::new(AtomicUsize::new(0)));
        let identity = include_bytes!("../../tests/tls/essai.p12");
        let identity = native_tls::Identity::from_pkcs12(identity, "essai").unwrap();
        let acceptor = native_tls::TlsAcceptor::new(identity).unwrap();
        let count = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let Ok(mut stream) = acceptor.accept(stream) else { continue };
                if !matches!(stream.read(&mut [0; 4096]), Ok(1..)) {
                    continue;
                }
                count.fetch_add(1, Ordering::SeqCst);
                let _ = stream.write_all(b"HTTP/1.1 200 -\r\nContent-Length: 2\r\n\r\nO");
                if silent {
                    std::thread::sleep(Duration::from_secs(8));
                }
                let _ = stream.write_all(b"K");
            }
        });
        (port, asked)
    }

    fn trusting() -> Secure {
        Secure { trusted: Some(include_bytes!("../../tests/tls/essai.der").to_vec()) }
    }

    fn wire(patience: u64, stop: Stop) -> Wire {
        Wire { stop, patience: Duration::from_secs(patience) }
    }

    fn key() -> [(&'static str, &'static str); 1] {
        [("Authorization", "Bearer cle-inventee")]
    }

    #[test]
    fn a_computer_nobody_vouches_for_is_told_nothing() {
        let (port, asked) = stranger(false);
        let wire = wire(10, Arc::new(|| false));
        let address = format!("https://localhost:{port}/v1");
        assert_eq!(wire.ask(&address, &key(), None).unwrap_err(), Fault::Unreached);
        // Vouched for, but under another name.
        let other = format!("https://127.0.0.1:{port}/v1");
        assert_eq!(wire.ask_through(trusting(), &other, &key(), None).unwrap_err(), Fault::Unreached);
        assert_eq!(asked.load(Ordering::SeqCst), 0);

        let mut answer = wire.ask_through(trusting(), &address, &key(), None).unwrap();
        assert_eq!(answer.body_mut().read_to_string().unwrap(), "OK");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_secure_answer_is_given_up_like_another() {
        for (patience, leaves, fault) in [(3, false, Fault::Late), (60, true, Fault::Stopped)] {
            let (port, _) = stranger(true);
            let left = Arc::new(AtomicBool::new(false));
            let stop = left.clone();
            // Windows takes its time with a computer it never saw.
            let wire = wire(patience, Arc::new(move || stop.load(Ordering::SeqCst)));
            let address = format!("https://localhost:{port}/v1");
            let mut answer = wire.ask_through(trusting(), &address, &key(), None).unwrap();
            let begun = Instant::now();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                left.store(leaves, Ordering::SeqCst);
            });
            let error = answer.body_mut().read_to_vec().unwrap_err();
            assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());
            assert_eq!(wire.broken(error.into_io()), fault);
        }
    }
}
