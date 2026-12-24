//! Authenticate the two devices before the host releases its direct-listener candidates.
//! A rendezvous never registers application lanes or starts a capture/input session.
use crate::{
    Problem,
    host::Gate,
    secure::{self, Initiator, ResponderParams},
    wire::{read_frame, write_frame},
};
use airhand_proto::{
    framing,
    handshake::{Confirm, MAX_MSG},
    minicbor,
    signal::{ClientMsg, ServerMsg},
};
use anyhow::{Result, anyhow, ensure};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

pub(crate) async fn host(
    gate: Arc<dyn Gate>,
    probe: crate::direct_listen::DirectProbe,
    relay: SocketAddr,
    id: u64,
    code: u32,
    init: Vec<u8>,
    mut from: mpsc::Receiver<Vec<u8>>,
    to: mpsc::Sender<ClientMsg>,
) -> Result<()> {
    let (noise_in, mut feed) = tokio::io::duplex(MAX_MSG * 2);
    let (mut noise_out, mut drain) = tokio::io::duplex(MAX_MSG * 2);
    let (mut noise_in, _) = tokio::io::split(noise_in);
    let handshake = async move {
        let (mut keys, _) = secure::respond(
            &init,
            &mut noise_out,
            async { Ok(&mut noise_in) },
            ResponderParams {
                code,
                gate: &*gate,
                approval_id: None,
            },
        )
        .await?;
        let mut confirm = Vec::new();
        ensure!(
            read_frame(&mut noise_in, MAX_MSG, &mut confirm).await?,
            "missing confirmation"
        );
        keys.opener.open(&mut confirm)?;
        framing::decode_known::<Confirm>(&confirm)?;
        let candidates = probe.candidates(relay).await;
        let encrypted = keys.sealer.seal(&minicbor::to_vec(candidates)?)?;
        write_frame(&mut noise_out, &encrypted).await?;
        let mut frame = Vec::new();
        ensure!(
            read_frame(&mut noise_in, MAX_MSG, &mut frame).await?,
            "missing controller candidates"
        );
        keys.opener.open(&mut frame)?;
        let candidates: Vec<SocketAddr> = minicbor::decode(&frame)?;
        ensure!(candidates.len() <= 32, "too many controller candidates");
        let candidates = candidates
            .into_iter()
            .filter(|addr| valid_candidate(*addr))
            .collect();
        let _punch = probe.punch_candidates(candidates);
        write_frame(&mut noise_out, &keys.sealer.seal(&minicbor::to_vec(true)?)?).await?;
        noise_out.shutdown().await?;
        tokio::time::sleep(Duration::from_millis(3200)).await;
        Ok::<_, anyhow::Error>(())
    };
    let outbound = async {
        let mut out = Vec::new();
        while read_frame(&mut drain, MAX_MSG, &mut out).await? {
            to.send(ClientMsg::DirectRendezvousHostData {
                rendezvous_id: id,
                data: std::mem::take(&mut out),
            })
            .await?;
        }
        Ok::<_, anyhow::Error>(())
    };
    let inbound = async {
        while let Some(packet) = from.recv().await {
            write_frame(&mut feed, &packet).await?;
        }
        Err::<(), _>(anyhow!("rendezvous closed"))
    };
    // Drain even a negative handshake reply before signalling completion.
    let exchange = async {
        let (result, sent) = tokio::join!(handshake, outbound);
        sent?;
        result
    };
    tokio::time::timeout(Duration::from_secs(8), async {
        tokio::select! {r=exchange => r, r=inbound => r}
    })
    .await??;
    Ok(())
}

pub(crate) async fn lookup(
    req_id: u32,
    to: mpsc::Sender<ClientMsg>,
    mut from: mpsc::Receiver<ServerMsg>,
    initiator: Initiator,
    candidates: impl std::future::Future<Output = Vec<SocketAddr>>,
) -> Result<([u8; 32], Vec<SocketAddr>)> {
    let (noise_in, mut feed) = tokio::io::duplex(MAX_MSG * 2);
    let (mut noise_out, mut drain) = tokio::io::duplex(MAX_MSG * 2);
    let (mut noise_in, _) = tokio::io::split(noise_in);
    let exchange = async {
        // Gather local routes while the peer gathers theirs. Only share the
        // result after Noise has authenticated the peer and decrypted its offer.
        let offer = async {
            let mut result = initiator.finish(&mut noise_in, &mut noise_out).await?;
            let mut frame = Vec::new();
            ensure!(
                read_frame(&mut noise_in, MAX_MSG, &mut frame).await?,
                "missing direct offer"
            );
            result.opener.open(&mut frame)?;
            let addrs: Vec<SocketAddr> = minicbor::decode(&frame)?;
            ensure!(addrs.len() <= 32, "too many candidates");
            anyhow::Ok((result, addrs, frame))
        };
        let ((mut result, addrs, mut frame), candidates) =
            tokio::try_join!(offer, async { anyhow::Ok(candidates.await) })?;
        write_frame(
            &mut noise_out,
            &result.sealer.seal(&minicbor::to_vec(candidates)?)?,
        )
        .await?;
        ensure!(
            read_frame(&mut noise_in, MAX_MSG, &mut frame).await?,
            "missing punch acknowledgment"
        );
        result.opener.open(&mut frame)?;
        ensure!(minicbor::decode::<bool>(&frame)?, "punch declined");
        Ok((result.secured.peer, addrs))
    };
    let send = async {
        let mut data = Vec::new();
        while read_frame(&mut drain, MAX_MSG, &mut data).await? {
            to.send(ClientMsg::DirectRendezvousData {
                req_id,
                data: std::mem::take(&mut data),
            })
            .await?;
        }
        Err(anyhow!("rendezvous writer closed"))
    };
    let receive = async {
        while let Some(msg) = from.recv().await {
            match msg {
                ServerMsg::DirectRendezvousData { data, .. } => {
                    write_frame(&mut feed, &data).await?
                }
                ServerMsg::DirectRendezvousStarted { error: Some(e), .. } => {
                    return Err(Problem::from(e).into());
                }
                ServerMsg::DirectRendezvousEnded { .. } => {
                    feed.shutdown().await?;
                    return std::future::pending().await;
                }
                _ => {}
            }
        }
        Err(anyhow!("rendezvous reader closed"))
    };
    tokio::select! { result = exchange => result, r = send => r, r = receive => r }
}

pub(crate) fn valid_candidate(addr: SocketAddr) -> bool {
    addr.port() != 0
        && !addr.ip().is_unspecified()
        && !addr.ip().is_loopback()
        && !addr.ip().is_multicast()
        && !crate::nic::is_fake_ip(addr.ip())
        && !matches!(addr.ip(), std::net::IpAddr::V4(ip) if ip.is_broadcast())
}
