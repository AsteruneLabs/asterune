use asterune_game_protocol::security::SessionKeys;

use super::*;

const ANY: Lane = Lane::GAMEPLAY;

fn pair(start: Instant) -> (Connection, Connection) {
    let keys = SessionKeys::from_shared_secret(&[0x5a; 32]);
    (
        Connection::client(start, keys.packet),
        Connection::server(start, keys.packet),
    )
}

fn pump(
    from: &mut Connection,
    to: &mut Connection,
    now: Instant,
    drop_nth: Option<usize>,
) -> Vec<Vec<u8>> {
    let mut wire = Vec::new();
    from.poll_transmit(now, &mut wire);
    let mut delivered = Vec::new();
    for (index, datagram) in wire.iter().enumerate() {
        if Some(index) == drop_nth {
            continue;
        }
        delivered.extend(to.handle_datagram(datagram, now));
    }
    delivered
}

#[test]
fn burst_ack_skips_retransmit() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    for i in 0..200u32 {
        a.send(Delivery::ReliableOrdered(ANY), &i.to_le_bytes());
    }
    let delivered = pump(&mut a, &mut b, start, None);
    assert_eq!(delivered.len(), 200);
    let mut acks = Vec::new();
    b.poll_transmit(start, &mut acks);
    let acks: Vec<_> = acks.into_iter().filter(|d| d[2] == kind::ACK).collect();
    assert_eq!(
        acks.len(),
        200_usize.div_ceil(33),
        "as many acks as cover the burst, no more"
    );
    for ack in &acks {
        a.handle_datagram(ack, start);
    }
    assert_eq!(a.stats().reliable_acked, 200);
    assert!(a.unacked.is_empty());
    let mut wire = Vec::new();
    a.poll_transmit(start + RTO + Duration::from_millis(1), &mut wire);
    assert!(
        wire.iter().all(|d| d[2] == kind::KEEPALIVE),
        "nothing to send again"
    );

    let (mut peer, mut c) = pair(start);
    let datagram = peer.seal_raw(reliable_datagram(0, 0, 0, 1, b"a"));
    c.handle_datagram(&datagram, start);
    let datagram = peer.seal_raw(reliable_datagram(40, 1, 0, 1, b"b"));
    c.handle_datagram(&datagram, start);
    let mut acks = Vec::new();
    c.poll_transmit(start, &mut acks);
    let acks: Vec<_> = acks.into_iter().filter(|d| d[2] == kind::ACK).collect();
    assert_eq!(acks.len(), 2);
    assert_eq!(u16::from_le_bytes([acks[0][11], acks[0][12]]), 40);
    assert_eq!(u16::from_le_bytes([acks[1][11], acks[1][12]]), 0);
    let (mut peer, mut d) = pair(start);
    let datagram = peer.seal_raw(reliable_datagram(100, 0, 0, 1, b"a"));
    d.handle_datagram(&datagram, start);
    let datagram = peer.seal_raw(reliable_datagram(132, 1, 0, 1, b"b"));
    d.handle_datagram(&datagram, start);
    let mut acks = Vec::new();
    d.poll_transmit(start, &mut acks);
    let acks: Vec<_> = acks.into_iter().filter(|d| d[2] == kind::ACK).collect();
    assert_eq!(acks.len(), 1);
    assert_eq!(
        u32::from_le_bytes([acks[0][13], acks[0][14], acks[0][15], acks[0][16]]),
        1 << 31
    );
}

fn reliable_datagram(
    seq: u16,
    message_id: u16,
    frag_index: u8,
    frag_count: u8,
    payload: &[u8],
) -> Vec<u8> {
    on_lane(ANY, seq, message_id, frag_index, frag_count, payload)
}

fn on_lane(
    lane: Lane,
    seq: u16,
    message_id: u16,
    frag_index: u8,
    frag_count: u8,
    payload: &[u8],
) -> Vec<u8> {
    let mut data = frame(kind::RELIABLE, RELIABLE_HEADER_BYTES + payload.len());
    data.extend_from_slice(&seq.to_le_bytes());
    data.push(lane.index());
    data.extend_from_slice(&message_id.to_le_bytes());
    data.push(frag_index);
    data.push(frag_count);
    data.extend_from_slice(payload);
    data
}

#[test]
fn message_ids_beyond_window_rejected() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    for id in [MAX_INBOUND_LEAD, MAX_INBOUND_LEAD + 1, 0x7FFE] {
        let datagram = a.seal_raw(reliable_datagram(id, id, 0, 1, b"x"));
        assert!(b.handle_datagram(&datagram, start).is_empty());
    }
    assert!(
        b.lanes[ANY.index() as usize].inbound.is_empty(),
        "nothing is held for an id past the window"
    );
    assert_eq!(b.stats().fragments_refused, 3);
    assert_eq!(
        b.recv_latest, None,
        "a refused fragment is not acknowledged"
    );
    assert_eq!(
        b.stats().protocol_violations,
        0,
        "a burst is not a misbehaving peer"
    );

    let count = MAX_INBOUND_LEAD as usize + 8;
    for i in 1..count {
        let id = i as u16;
        let datagram = a.seal_raw(reliable_datagram(id, id, 0, 1, format!("m{i}").as_bytes()));
        assert!(b.handle_datagram(&datagram, start).is_empty());
    }
    assert_eq!(
        b.lanes[ANY.index() as usize].inbound.len(),
        MAX_INBOUND_LEAD as usize - 1
    );
    assert_eq!(b.stats().fragments_refused, 3 + 8);
    let mut rest = Vec::new();
    for i in std::iter::once(0).chain(MAX_INBOUND_LEAD as usize..count) {
        let id = i as u16;
        let seq = (count + i) as u16;
        let datagram = a.seal_raw(reliable_datagram(seq, id, 0, 1, format!("m{i}").as_bytes()));
        rest.extend(b.handle_datagram(&datagram, start));
    }
    assert_eq!(rest.len(), count, "the refused tail is taken once in reach");
    assert_eq!(rest[count - 1], b"m1031".to_vec());
    assert!(b.lanes[ANY.index() as usize].inbound.is_empty());
    assert_eq!(b.inbound_bytes, 0);
}

#[test]
fn incomplete_messages_byte_budget() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    let chunk = vec![7u8; MAX_FRAGMENT];
    let per_message = MAX_FRAGMENT * 254;
    let fits = MAX_INBOUND_BYTES / per_message;
    let mut seq = 0u16;
    for id in 0..(fits as u16 + 1) {
        for index in 1..255u8 {
            let datagram = a.seal_raw(reliable_datagram(seq, id, index, 255, &chunk));
            b.handle_datagram(&datagram, start);
            seq = seq.wrapping_add(1);
        }
    }
    assert!(b.inbound_bytes <= MAX_INBOUND_BYTES, "{}", b.inbound_bytes);
    assert!(b.stats().fragments_refused > 0);
    assert_eq!(b.stats().protocol_violations, 0);
    let held = b.inbound_bytes;

    let datagram = a.seal_raw(reliable_datagram(seq, 0, 0, 255, b"head"));
    let delivered = b.handle_datagram(&datagram, start);
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].len(), 4 + per_message);
    assert_eq!(b.inbound_bytes, held - per_message);
    let held_now: usize = b
        .lanes
        .iter()
        .flat_map(|lane| lane.inbound.values())
        .map(|m| m.bytes)
        .sum();
    assert_eq!(held_now, b.inbound_bytes);
}

#[test]
fn unacknowledging_peer_reported_backlogged() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    let body = vec![1u8; MAX_FRAGMENT * 10];
    let mut sent = 0;
    while !a.is_backlogged() {
        a.send(Delivery::ReliableOrdered(ANY), &body);
        sent += body.len();
    }
    assert!(sent > MAX_UNACKED_BYTES && sent <= MAX_UNACKED_BYTES + body.len());
    assert_eq!(a.unacked_bytes, sent);
    let delivered = pump(&mut a, &mut b, start, None);
    pump(&mut b, &mut a, start, None);
    assert!(!delivered.is_empty());
    assert_eq!(a.unacked_bytes, sent - SEND_WINDOW * MAX_FRAGMENT);

    let (mut c, _) = pair(start);
    for i in 0..(MAX_UNRELIABLE_QUEUE + 5) {
        assert!(c.send(Delivery::Unreliable(ANY), &(i as u32).to_le_bytes()));
    }
    assert_eq!(c.unreliable_queue.len(), MAX_UNRELIABLE_QUEUE);
    assert_eq!(
        c.unreliable_queue[0][3 + UNRELIABLE_HEADER_BYTES..],
        5u32.to_le_bytes()
    );
    assert!(!c.send(Delivery::Unreliable(ANY), &vec![0u8; MAX_FRAGMENT + 1]));
    assert_eq!(c.stats().unreliable_refused, 1);
    assert_eq!(c.unreliable_queue.len(), MAX_UNRELIABLE_QUEUE);
}

#[test]
fn malformed_fragments_trigger_disconnect() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    let too_long = vec![0u8; MAX_FRAGMENT + 1];
    let malformed = [
        reliable_datagram(0, 0, 0, 0, b"zero count"),
        reliable_datagram(1, 0, 2, 2, b"index past count"),
        reliable_datagram(2, 0, 0, 1, &too_long),
    ];
    for datagram in malformed {
        let datagram = a.seal_raw(datagram);
        assert!(b.handle_datagram(&datagram, start).is_empty());
    }
    assert_eq!(b.stats().protocol_violations, 3);
    assert!(b.lanes.iter().all(|lane| lane.inbound.is_empty()));

    let datagram = a.seal_raw(reliable_datagram(3, 1, 0, 3, b"a"));
    b.handle_datagram(&datagram, start);
    let datagram = a.seal_raw(reliable_datagram(4, 1, 0, 2, b"a"));
    b.handle_datagram(&datagram, start);
    assert_eq!(b.stats().protocol_violations, 4);
    assert!(!b.remote_closed());

    let mut seq = 5u16;
    while b.stats().protocol_violations < MAX_PROTOCOL_VIOLATIONS {
        let datagram = a.seal_raw(reliable_datagram(seq, 0, 0, 0, b""));
        b.handle_datagram(&datagram, start);
        seq += 1;
    }
    assert!(
        b.remote_closed(),
        "a peer that keeps sending nonsense is gone"
    );
}

#[test]
fn reliable_messages_arrive_in_order() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    a.send(Delivery::ReliableOrdered(ANY), b"first");
    a.send(Delivery::ReliableOrdered(ANY), b"second");
    let delivered = pump(&mut a, &mut b, start, None);
    assert_eq!(delivered, vec![b"first".to_vec(), b"second".to_vec()]);
}

#[test]
fn dropped_fragment_is_retransmitted() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    a.send(Delivery::ReliableOrdered(ANY), b"first");
    a.send(Delivery::ReliableOrdered(ANY), b"second");
    let delivered = pump(&mut a, &mut b, start, Some(0));
    assert!(delivered.is_empty());
    pump(&mut b, &mut a, start, None);
    let later = start + Duration::from_millis(250);
    let delivered = pump(&mut a, &mut b, later, None);
    assert_eq!(delivered, vec![b"first".to_vec(), b"second".to_vec()]);
}

#[test]
fn large_messages_fragment_and_reassemble() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    let big: Vec<u8> = (0..(MAX_FRAGMENT * 3 + 17)).map(|i| i as u8).collect();
    a.send(Delivery::ReliableOrdered(ANY), &big);
    let delivered = pump(&mut a, &mut b, start, None);
    assert_eq!(delivered, vec![big]);
}

#[test]
fn acked_fragments_stop_retransmitting() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    a.send(Delivery::ReliableOrdered(ANY), b"hello");
    pump(&mut a, &mut b, start, None);
    pump(&mut b, &mut a, start, None);
    let later = start + Duration::from_millis(500);
    let mut wire = Vec::new();
    a.poll_transmit(later, &mut wire);
    assert!(wire.iter().all(|d| d[2] == super::kind::KEEPALIVE));
    let stats = a.stats();
    assert_eq!(stats.reliable_transmissions, 1);
    assert_eq!(stats.reliable_acked, 1);
    assert_eq!(stats.retransmissions, 0);
    assert_eq!(stats.smoothed_rtt, Some(Duration::ZERO));
}

#[test]
fn unreliable_is_fire_and_forget() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    a.send(Delivery::Unreliable(ANY), b"physics");
    let delivered = pump(&mut a, &mut b, start, None);
    assert_eq!(delivered, vec![b"physics".to_vec()]);
    let mut wire = Vec::new();
    a.poll_transmit(start, &mut wire);
    assert!(wire.is_empty());
}

#[test]
fn duplicate_datagrams_deduplicated() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    a.send(Delivery::ReliableOrdered(ANY), b"only-once");
    let mut wire = Vec::new();
    a.poll_transmit(start, &mut wire);
    let first = b.handle_datagram(&wire[0], start);
    let second = b.handle_datagram(&wire[0], start);
    assert_eq!(first, vec![b"only-once".to_vec()]);
    assert!(second.is_empty());
}

#[test]
fn retransmits_excluded_from_rtt() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    a.send(Delivery::ReliableOrdered(ANY), b"retry");
    pump(&mut a, &mut b, start, Some(0));
    let later = start + Duration::from_millis(250);
    pump(&mut a, &mut b, later, None);
    pump(&mut b, &mut a, later, None);
    let stats = a.stats();
    assert_eq!(stats.reliable_transmissions, 2);
    assert_eq!(stats.retransmissions, 1);
    assert_eq!(stats.reliable_acked, 1);
    assert_eq!(stats.smoothed_rtt, None);
}

#[test]
fn unauthenticated_datagrams_ignored() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    let stranger_keys = SessionKeys::from_shared_secret(&[0x77; 32]);
    let mut stranger = Connection::client(start, stranger_keys.packet);
    let late = start + TIMEOUT + Duration::from_millis(1);

    let forged = [
        stranger.disconnect_datagram(),
        stranger.seal_raw(frame(kind::KEEPALIVE, 0)),
        stranger.seal_raw(reliable_datagram(0, 0, 0, 1, b"forged")),
    ];
    for datagram in &forged {
        assert!(b.handle_datagram(datagram, late).is_empty());
    }
    assert!(!b.remote_closed(), "a disconnect the peer did not send");
    assert!(b.is_timed_out(late), "a keepalive the peer did not send");
    assert!(
        b.lanes.iter().all(|lane| lane.inbound.is_empty()),
        "a fragment the peer did not send"
    );
    assert_eq!(b.stats().packets_rejected, 3);
    assert_eq!(b.stats().packets_received, 0);

    a.send(Delivery::ReliableOrdered(ANY), b"keep me");
    let mut wire = Vec::new();
    a.poll_transmit(start, &mut wire);
    let mut ack = frame(kind::ACK, 6);
    ack.extend_from_slice(&0u16.to_le_bytes());
    ack.extend_from_slice(&u32::MAX.to_le_bytes());
    let forged_ack = stranger.seal_raw(ack);
    a.handle_datagram(&forged_ack, start);
    assert_eq!(a.unacked.len(), 1, "the fragment is still outstanding");

    let mut tampered = wire[0].clone();
    tampered[HEADER_BYTES + PACKET_NUMBER_BYTES + RELIABLE_HEADER_BYTES] ^= 0x01;
    assert!(b.handle_datagram(&tampered, start).is_empty());
    assert_eq!(b.stats().packets_rejected, 4);
    assert_eq!(
        b.handle_datagram(&wire[0], start),
        vec![b"keep me".to_vec()]
    );
    assert!(b.handle_datagram(&wire[0], start).is_empty());
    assert_eq!(b.stats().packets_rejected, 5);
    assert_eq!(b.stats().packets_received, 1);
}

#[test]
fn packet_loss_from_packet_numbers() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    for i in 0..10u32 {
        a.send(Delivery::Unreliable(ANY), &i.to_le_bytes());
    }
    let mut wire = Vec::new();
    a.poll_transmit(start, &mut wire);
    for (index, datagram) in wire.iter().enumerate() {
        if index % 5 == 2 {
            continue;
        }
        b.handle_datagram(datagram, start);
    }
    let stats = b.stats();
    assert_eq!(stats.packets_received, 8);
    assert_eq!(stats.packets_lost, 2);
    assert!((stats.packet_loss_percent() - 20.0).abs() < 1e-3);
    assert_eq!(stats.retransmissions, 0, "loss is not retransmissions");
}

#[test]
fn retransmission_timeout_adapts_and_backs_off() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    a.send(Delivery::ReliableOrdered(ANY), b"probe");
    let mut wire = Vec::new();
    a.poll_transmit(start, &mut wire);
    let arrive = start + Duration::from_millis(300);
    for datagram in &wire {
        b.handle_datagram(datagram, arrive);
    }
    let mut acks = Vec::new();
    b.poll_transmit(arrive, &mut acks);
    let back = start + Duration::from_millis(600);
    for datagram in &acks {
        a.handle_datagram(datagram, back);
    }
    assert_eq!(a.stats().smoothed_rtt, Some(Duration::from_millis(600)));
    assert_eq!(a.stats().rtt_variance, Duration::from_millis(300));
    assert_eq!(a.stats().rto(), Duration::from_millis(1800));

    a.send(Delivery::ReliableOrdered(ANY), b"patient");
    let sent = back;
    wire.clear();
    a.poll_transmit(sent, &mut wire);
    assert_eq!(wire.len(), 1);
    let reliable = |wire: &[Vec<u8>]| wire.iter().filter(|d| d[2] == kind::RELIABLE).count();
    wire.clear();
    a.poll_transmit(sent + Duration::from_millis(1700), &mut wire);
    assert_eq!(reliable(&wire), 0, "not yet due (a keepalive may go)");
    a.poll_transmit(sent + Duration::from_millis(1800), &mut wire);
    assert_eq!(
        reliable(&wire),
        1,
        "first retransmission at the adaptive RTO"
    );
    assert_eq!(a.stats().retransmissions, 1);

    let second = sent + Duration::from_millis(1800);
    wire.clear();
    a.poll_transmit(second + Duration::from_millis(1900), &mut wire);
    assert_eq!(reliable(&wire), 0, "the backed-off wait is not over");
    a.poll_transmit(second + MAX_RTO, &mut wire);
    assert_eq!(reliable(&wire), 1);
    assert_eq!(a.stats().retransmissions, 2);
}

#[test]
fn message_ids_limited_to_half_range() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    let mut sent = 0u32;
    while !a.is_backlogged() {
        a.send(Delivery::ReliableOrdered(ANY), b"x");
        sent += 1;
    }
    assert_eq!(sent, u32::from(MAX_OUTSTANDING_MESSAGES));
    assert!(a.unacked_bytes < MAX_UNACKED_BYTES);

    let far_ahead = 0u16.wrapping_sub(MAX_OUTSTANDING_MESSAGES + 1);
    let datagram = a.seal_raw(reliable_datagram(9, far_ahead, 0, 1, b"far"));
    assert!(b.handle_datagram(&datagram, start).is_empty());
    assert_eq!(b.stats().fragments_refused, 1);
    assert_eq!(b.recv_latest, None);
    b.lanes[ANY.index() as usize].next_deliver = 5;
    let datagram = a.seal_raw(reliable_datagram(10, 4, 0, 1, b"dup"));
    assert!(b.handle_datagram(&datagram, start).is_empty());
    assert_eq!(b.recv_latest, Some(10), "acknowledged as already delivered");
}

#[test]
fn lane_loss_isolated() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    a.send(Delivery::ReliableOrdered(Lane::BULK), b"bulk-1");
    a.send(Delivery::ReliableOrdered(Lane::GAMEPLAY), b"shot-1");
    a.send(Delivery::ReliableOrdered(Lane::BULK), b"bulk-2");
    a.send(Delivery::ReliableOrdered(Lane::GAMEPLAY), b"shot-2");

    let delivered = pump(&mut a, &mut b, start, Some(0));
    assert_eq!(
        delivered,
        vec![b"shot-1".to_vec(), b"shot-2".to_vec()],
        "gameplay arrived while bulk waits for its retransmission"
    );

    pump(&mut b, &mut a, start, None);
    let later = start + RTO + Duration::from_millis(1);
    let delivered = pump(&mut a, &mut b, later, None);
    assert_eq!(delivered, vec![b"bulk-1".to_vec(), b"bulk-2".to_vec()]);
}

#[test]
fn lanes_order_and_number_independently() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    for lane in [Lane::CONTROL, Lane::BULK] {
        a.send(Delivery::ReliableOrdered(lane), b"first");
        a.send(Delivery::ReliableOrdered(lane), b"second");
        assert_eq!(a.lanes[lane.index() as usize].next_message_id, 2);
    }
    assert_eq!(a.lanes[Lane::GAMEPLAY.index() as usize].next_message_id, 0);

    let mut wire = Vec::new();
    a.poll_transmit(start, &mut wire);
    let mut delivered = Vec::new();
    for datagram in wire.iter().rev() {
        delivered.extend(b.handle_datagram(datagram, start));
    }
    let firsts: Vec<usize> = delivered
        .iter()
        .enumerate()
        .filter(|(_, m)| m.as_slice() == b"first")
        .map(|(i, _)| i)
        .collect();
    let seconds: Vec<usize> = delivered
        .iter()
        .enumerate()
        .filter(|(_, m)| m.as_slice() == b"second")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(firsts.len(), 2);
    assert_eq!(seconds.len(), 2);
    assert!(
        firsts[0] < seconds[0] && firsts[1] < seconds[1],
        "{delivered:?}"
    );
}

#[test]
fn stale_sequenced_packet_dropped() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    for pose in [b"pose-1", b"pose-2", b"pose-3"] {
        a.send(Delivery::UnreliableSequenced(Lane::GAMEPLAY), pose);
    }
    let mut wire = Vec::new();
    a.poll_transmit(start, &mut wire);
    let mut delivered = Vec::new();
    for datagram in wire.iter().rev() {
        delivered.extend(b.handle_datagram(datagram, start));
    }
    assert_eq!(
        delivered,
        vec![b"pose-3".to_vec()],
        "the two stale samples are dropped"
    );
    assert_eq!(b.stats().unreliable_stale, 2);

    a.send(Delivery::UnreliableSequenced(Lane::STATE), b"state-1");
    wire.clear();
    a.poll_transmit(start, &mut wire);
    let delivered: Vec<Vec<u8>> = wire
        .iter()
        .flat_map(|d| b.handle_datagram(d, start))
        .collect();
    assert_eq!(delivered, vec![b"state-1".to_vec()]);

    let (mut c, mut d) = pair(start);
    for effect in [b"hit-1", b"hit-2", b"hit-3"] {
        c.send(Delivery::Unreliable(Lane::GAMEPLAY), effect);
    }
    wire.clear();
    c.poll_transmit(start, &mut wire);
    let mut delivered = Vec::new();
    for datagram in wire.iter().rev() {
        delivered.extend(d.handle_datagram(datagram, start));
    }
    assert_eq!(delivered.len(), 3);
    assert_eq!(d.stats().unreliable_stale, 0);
}

#[test]
fn invalid_lane_is_protocol_violation() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    let mut datagram = frame(kind::RELIABLE, RELIABLE_HEADER_BYTES + 1);
    datagram.extend_from_slice(&0u16.to_le_bytes());
    datagram.push(Lane::COUNT);
    datagram.extend_from_slice(&0u16.to_le_bytes());
    datagram.push(0);
    datagram.push(1);
    datagram.push(b'x');
    let datagram = a.seal_raw(datagram);
    assert!(b.handle_datagram(&datagram, start).is_empty());
    assert_eq!(b.stats().protocol_violations, 1);

    let mut datagram = frame(kind::UNRELIABLE, UNRELIABLE_HEADER_BYTES);
    datagram.push(200);
    datagram.push(0);
    datagram.extend_from_slice(&0u16.to_le_bytes());
    let datagram = a.seal_raw(datagram);
    assert!(b.handle_datagram(&datagram, start).is_empty());
    assert_eq!(b.stats().protocol_violations, 2);
}

#[test]
fn message_window_is_per_lane() {
    let start = Instant::now();
    let (mut a, _) = pair(start);
    let mut sent = 0u32;
    while !a.is_backlogged() {
        a.send(Delivery::ReliableOrdered(Lane::BULK), b"x");
        sent += 1;
    }
    assert_eq!(sent, u32::from(MAX_OUTSTANDING_MESSAGES));
    assert_eq!(a.lanes[Lane::GAMEPLAY.index() as usize].next_message_id, 0);
    assert_eq!(a.outstanding_messages(), MAX_OUTSTANDING_MESSAGES);
}

#[test]
fn connect_cookies_bind_address_and_expire() {
    let cookies = ConnectCookie::generate();
    let addr: std::net::SocketAddr = "203.0.113.7:40000".parse().unwrap();
    let other: std::net::SocketAddr = "203.0.113.7:40001".parse().unwrap();
    let cookie = cookies.mint(&addr, 1_000);
    assert!(cookies.verify(&addr, &cookie, 1_000));
    assert!(
        cookies.verify(&addr, &cookie, 1_029),
        "still the same bucket"
    );
    assert!(
        cookies.verify(&addr, &cookie, 1_040),
        "the bucket before is honoured"
    );
    assert!(
        !cookies.verify(&addr, &cookie, 1_080),
        "two buckets on it has expired"
    );
    assert!(
        !cookies.verify(&other, &cookie, 1_000),
        "another port is another requester"
    );
    assert!(
        !ConnectCookie::generate().verify(&addr, &cookie, 1_000),
        "another key"
    );

    let request = connect_request_datagram(Some(&cookie), b"payload");
    assert_eq!(
        parse(&request),
        Some(Packet::ConnectRequest {
            cookie: Some(cookie),
            payload: b"payload"
        })
    );
    assert_eq!(
        parse(&connect_request_datagram(None, b"payload")),
        Some(Packet::ConnectRequest {
            cookie: None,
            payload: b"payload"
        })
    );
    assert_eq!(
        parse(&connect_challenge_datagram(&cookie)),
        Some(Packet::ConnectChallenge(cookie))
    );
}

#[test]
fn large_message_respects_send_window() {
    let start = Instant::now();
    let (mut a, mut b) = pair(start);
    let body: Vec<u8> = (0..MAX_FRAGMENT * 250).map(|i| i as u8).collect();
    for _ in 0..3 {
        a.send(Delivery::ReliableOrdered(ANY), &body);
    }
    let mut delivered = Vec::new();
    let mut rounds = 0;
    while delivered.len() < 3 {
        let mut wire = Vec::new();
        a.poll_transmit(start, &mut wire);
        let reliable = wire.len();
        assert!(reliable <= SEND_WINDOW, "{reliable} datagrams in one burst");
        for datagram in &wire {
            delivered.extend(b.handle_datagram(datagram, start));
        }
        pump(&mut b, &mut a, start, None);
        rounds += 1;
        assert!(rounds < 10, "the messages never finished");
    }
    assert!(delivered.iter().all(|message| *message == body));
    assert_eq!(a.stats().retransmissions, 0);
}
