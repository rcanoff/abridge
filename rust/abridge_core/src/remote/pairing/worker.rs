use std::{future::Future, num::NonZeroUsize, sync::Arc, time::Duration};

use abridge_remote::{PAIR_HELLO, PAIR_PORT, PAIRED, SAVED, peer_id, read_line, write_line};
use tailcat_rust::{Address, Admission, Server, ServerConfig, TcpBufferSize, UdpMode};
use tokio::{
  io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
  sync::{oneshot, watch},
  time::{sleep, timeout},
};
use zeroize::Zeroizing;

use super::{LiveGrants, Phase, RemoteHost, Session};

const LIFETIME: Duration = Duration::from_secs(5 * 60);
const STARTUP: Duration = Duration::from_secs(20);
const IO_LIMIT: Duration = Duration::from_secs(10);
const CONFIRMATION: Duration = Duration::from_secs(30);

type Completion = oneshot::Sender<()>;

impl Session {
  pub(super) async fn listen(&self, host: RemoteHost, address: Address, grants: watch::Sender<Arc<LiveGrants>>) {
    // Keep ownership outside the cancellable future so every started actor is joined.
    let mut endpoint = None;
    let service = async {
      if host.region_id <= 0 || address.region_id() != Some(host.region_id) || !address.has_psk() {
        return None;
      }
      let config = ServerConfig {
        region_id: host.region_id,
        admission: Admission::Any,
        udp: UdpMode::Disabled,
        max_streams_per_peer: NonZeroUsize::new(1),
        tcp_buffer_size: TcpBufferSize::KiB128,
        // Tailcat generates a fresh identity and PSK when neither is supplied.
        ..Default::default()
      };
      let server = endpoint.insert(timeout(STARTUP, Server::start(config)).await.ok()?.ok()?);
      let mut listener = timeout(IO_LIMIT, server.listen(PAIR_PORT)).await.ok()?.ok()?;
      self.publish(Phase::Inviting(Zeroizing::new(server.address().encode())))?;
      let stream = listener.accept().await.ok()?;
      drop(listener);
      let peer = peer_id(stream.peer_key());
      let permanent = Zeroizing::new(address.encode());
      let done = self.exchange(stream, peer, host, &permanent).await?;
      server.drain_tcp(IO_LIMIT).await.ok()?;
      Some(done)
    };
    let done = self.supervise(LIFETIME, grants.closed(), service).await;
    if let Some(server) = endpoint {
      let _ = server.close().await;
    }
    if let Some(done) = done {
      self.complete(done);
    }
  }

  /// Release the invitation's slot before waking `finish`.
  pub(super) fn complete(&self, done: Completion) {
    let _ = self.publish(Phase::Complete);
    let _ = done.send(());
  }

  /// `closed` resolves once the permanent listener stops admitting peers. Its address is then
  /// useless, so this wins over an approval that is already queued.
  pub(super) async fn supervise(
    &self,
    lifetime: Duration,
    closed: impl Future<Output = ()>,
    service: impl Future<Output = Option<Completion>>,
  ) -> Option<Completion> {
    let done = tokio::select! {
      biased;
      _ = self.stop.notified() => None,
      _ = closed => None,
      _ = sleep(lifetime) => None,
      done = service => done,
    };
    if done.is_none() {
      *self.phase() = Phase::Failed;
    }
    done
  }

  pub(super) async fn exchange(
    &self,
    stream: impl AsyncRead + AsyncWrite + Unpin,
    peer_key: String,
    host: RemoteHost,
    permanent: &str,
  ) -> Option<Completion> {
    self.publish(Phase::Waiting)?;
    let mut stream = BufReader::with_capacity(64, stream);
    let mut line = Vec::with_capacity(PAIR_HELLO.len());
    timeout(IO_LIMIT, expect(&mut stream, &mut line, PAIR_HELLO))
      .await
      .ok()??;
    let (approve, approved) = oneshot::channel();
    self.publish(Phase::Claimed {
      peer_key,
      approve: Some(approve),
    })?;
    // A disconnect or a premature SAVED invalidates the claim, even with approval queued.
    let mut saved = tokio::select! {
      biased;
      _ = stream.fill_buf() => return None,
      reply = approved => reply.ok()?,
    };
    let save = async {
      write_line(&mut stream, permanent.as_bytes()).await.ok()?;
      expect(&mut stream, &mut line, SAVED).await
    };
    tokio::select! {
      biased;
      _ = saved.closed() => return None,
      result = timeout(IO_LIMIT, save) => result.ok()??,
    }
    let (finish, persisted) = oneshot::channel();
    saved.send((host, finish)).ok()?;
    let done = timeout(CONFIRMATION, persisted).await.ok()?.ok()?;
    timeout(IO_LIMIT, async {
      stream.write_all(PAIRED).await?;
      stream.shutdown().await
    })
    .await
    .ok()?
    .ok()?;
    Some(done)
  }
}

async fn expect(reader: &mut BufReader<impl AsyncRead + Unpin>, line: &mut Vec<u8>, frame: &[u8]) -> Option<()> {
  if !read_line(reader, line, frame.len()).await.ok()? || !reader.buffer().is_empty() {
    return None;
  }
  line.push(b'\n');
  (line == frame).then_some(())
}
