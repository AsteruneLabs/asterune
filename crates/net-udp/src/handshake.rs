use asterune_game_protocol::security::{HandshakeKeyPair, SessionKeys};
use asterune_game_protocol::{
    ConnectAccept, ConnectDeny, ConnectRequest, SERVER_TICK_RATE, SecureCodec,
    connect_accept_proof, decode, encode,
};

use crate::datagram::{self as transport, CONNECT_COOKIE_BYTES, Connection, Packet};

#[derive(Debug)]
pub enum HandshakeStep {
    Waiting,
    Challenged,
    Accepted(Established),
    Denied(ConnectDeny),
    Ignored(&'static str),
}

#[derive(Debug)]
pub struct Established {
    pub accept: ConnectAccept,
    pub keys: SessionKeys,
}

impl Established {
    pub fn connection(&self, now: asterune_platform::time::Instant) -> Connection {
        Connection::client(now, self.keys.packet)
    }

    pub fn codec(&self) -> SecureCodec {
        SecureCodec::client(self.keys)
    }
}

pub struct ClientHandshake {
    payload: Vec<u8>,
    keypair: HandshakeKeyPair,
    client_public_key: [u8; asterune_game_protocol::HANDSHAKE_PUBLIC_KEY_BYTES],
    accept_key: Option<[u8; 32]>,
    cookie: Option<[u8; CONNECT_COOKIE_BYTES]>,
}

impl ClientHandshake {
    pub fn new(
        request: &ConnectRequest,
        keypair: HandshakeKeyPair,
        accept_key: Option<[u8; 32]>,
    ) -> Result<Self, bincode::Error> {
        Ok(Self {
            payload: encode(request)?,
            client_public_key: keypair.public_key(),
            keypair,
            accept_key,
            cookie: None,
        })
    }

    pub fn request_datagram(&self) -> Vec<u8> {
        transport::connect_request_datagram(self.cookie.as_ref(), &self.payload)
    }

    pub fn handle(&mut self, datagram: &[u8]) -> HandshakeStep {
        match transport::parse(datagram) {
            Some(Packet::ConnectChallenge(cookie)) => {
                self.cookie = Some(cookie);
                HandshakeStep::Challenged
            }
            Some(Packet::ConnectAccept(payload)) => {
                let Ok(accept) = decode::<ConnectAccept>(payload) else {
                    return HandshakeStep::Ignored("game server sent an invalid accept");
                };
                match self.check(&accept) {
                    Ok(()) => HandshakeStep::Accepted(Established {
                        keys: self.keypair.derive_session(accept.server_public_key),
                        accept,
                    }),
                    Err(reason) => HandshakeStep::Ignored(reason),
                }
            }
            Some(Packet::ConnectDeny(payload)) => {
                HandshakeStep::Denied(decode::<ConnectDeny>(payload).unwrap_or_else(|_| {
                    ConnectDeny {
                        code: "denied".into(),
                        message: "Connection denied".into(),
                    }
                }))
            }
            _ => HandshakeStep::Waiting,
        }
    }

    fn check(&self, accept: &ConnectAccept) -> Result<(), &'static str> {
        if !accept.capabilities.supports_required() {
            return Err("game server accepted without required protocol capabilities");
        }
        if u32::from(accept.tick_rate) != SERVER_TICK_RATE {
            return Err("game server runs at a tick rate this client does not support");
        }
        if let Some(accept_key) = &self.accept_key {
            let Some(proof) = &accept.accept_proof else {
                return Err("game server accept carries no proof of identity");
            };
            let expected = connect_accept_proof(accept_key, &self.client_public_key, accept);
            if !constant_time_eq(&expected, proof) {
                return Err("game server accept failed identity verification");
            }
        }
        Ok(())
    }
}

fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use asterune_game_protocol::{PROTOCOL_VERSION, ProtocolCapabilities, accept_binding_key};

    use super::*;

    fn request(keypair: &HandshakeKeyPair) -> ConnectRequest {
        ConnectRequest {
            protocol_version: PROTOCOL_VERSION,
            capabilities: ProtocolCapabilities::CURRENT,
            join_token: "token-1".into(),
            join_payload: Default::default(),
            client_public_key: keypair.public_key(),
            binding_session: Some("session-1".into()),
            binding_proof: Some([0u8; 32]),
            local_blobs: None,
            blob_cache: false,
        }
    }

    fn accept_from(server: &HandshakeKeyPair, proof: Option<[u8; 32]>) -> ConnectAccept {
        ConnectAccept {
            player_id: 41,
            tick_rate: SERVER_TICK_RATE as u16,
            capabilities: ProtocolCapabilities::CURRENT,
            server_public_key: server.public_key(),
            accept_proof: proof,
        }
    }

    fn accept_datagram(accept: &ConnectAccept) -> Vec<u8> {
        transport::connect_accept_datagram(&encode(accept).unwrap())
    }

    #[test]
    fn bound_client_requires_proven_accept() {
        let mac_key = [0x42u8; 32];
        let client = HandshakeKeyPair::generate();
        let request = request(&client);
        let accept_key = accept_binding_key(&mac_key, "session-1", "token-1", &client.public_key());
        let mut handshake = ClientHandshake::new(&request, client, Some(accept_key)).unwrap();
        let client_public_key = request.client_public_key;

        let impostor = HandshakeKeyPair::generate();
        let forged = accept_from(&impostor, None);
        assert!(matches!(
            handshake.handle(&accept_datagram(&forged)),
            HandshakeStep::Ignored("game server accept carries no proof of identity")
        ));
        let mut forged = accept_from(&impostor, None);
        forged.accept_proof = Some(connect_accept_proof(
            &[9u8; 32],
            &client_public_key,
            &forged,
        ));
        assert!(matches!(
            handshake.handle(&accept_datagram(&forged)),
            HandshakeStep::Ignored("game server accept failed identity verification")
        ));

        let server = HandshakeKeyPair::generate();
        let mut genuine = accept_from(&server, None);
        genuine.accept_proof = Some(connect_accept_proof(
            &accept_key,
            &client_public_key,
            &genuine,
        ));
        let mut replayed = genuine.clone();
        replayed.player_id = 42;
        assert!(matches!(
            handshake.handle(&accept_datagram(&replayed)),
            HandshakeStep::Ignored("game server accept failed identity verification")
        ));
        let mut rekeyed = genuine.clone();
        rekeyed.server_public_key = impostor.public_key();
        assert!(matches!(
            handshake.handle(&accept_datagram(&rekeyed)),
            HandshakeStep::Ignored(_)
        ));

        let HandshakeStep::Accepted(established) = handshake.handle(&accept_datagram(&genuine))
        else {
            panic!("the genuine accept is taken");
        };
        assert_eq!(established.accept.player_id, 41);
        assert_eq!(established.keys, server.derive_session(client_public_key));
    }

    #[test]
    fn unbound_client_checks_accept_terms() {
        let client = HandshakeKeyPair::generate();
        let mut request = request(&client);
        request.binding_session = None;
        request.binding_proof = None;
        let mut handshake = ClientHandshake::new(&request, client, None).unwrap();
        let server = HandshakeKeyPair::generate();

        let mut wrong_rate = accept_from(&server, None);
        wrong_rate.tick_rate = 30;
        assert!(matches!(
            handshake.handle(&accept_datagram(&wrong_rate)),
            HandshakeStep::Ignored("game server runs at a tick rate this client does not support")
        ));
        let mut weak = accept_from(&server, None);
        weak.capabilities.authenticated_encryption = false;
        assert!(matches!(
            handshake.handle(&accept_datagram(&weak)),
            HandshakeStep::Ignored(_)
        ));
        assert!(matches!(
            handshake.handle(&accept_datagram(&accept_from(&server, None))),
            HandshakeStep::Accepted(_)
        ));
    }

    #[test]
    fn challenge_adds_cookie_to_request() {
        let client = HandshakeKeyPair::generate();
        let request = request(&client);
        let mut handshake = ClientHandshake::new(&request, client, None).unwrap();
        let bare = handshake.request_datagram();
        assert!(matches!(
            transport::parse(&bare),
            Some(Packet::ConnectRequest { cookie: None, .. })
        ));

        let cookie = [7u8; CONNECT_COOKIE_BYTES];
        assert!(matches!(
            handshake.handle(&transport::connect_challenge_datagram(&cookie)),
            HandshakeStep::Challenged
        ));
        let with_cookie = handshake.request_datagram();
        let Some(Packet::ConnectRequest {
            cookie: Some(sent),
            payload,
        }) = transport::parse(&with_cookie)
        else {
            panic!("the request now carries the cookie");
        };
        assert_eq!(sent, cookie);
        assert_eq!(decode::<ConnectRequest>(payload).unwrap(), request);

        assert!(matches!(
            handshake.handle(&transport::connect_deny_datagram(
                &encode(&ConnectDeny { code: "full".into(), message: "Server is full".into() }).unwrap()
            )),
            HandshakeStep::Denied(ConnectDeny { code, .. }) if code == "full"
        ));
    }
}
