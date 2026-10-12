//! Explicit conversion keeps key material out of logging and the storage format stable.
use bridge_core::settings::Bond;
use trouble_host::prelude::*;
pub fn encode(bond: &BondInformation, kind: AddrKind) -> Bond {
    Bond {
        address: bond.identity.bd_addr.into_inner(),
        random_address: kind == AddrKind::RANDOM,
        authenticated: bond.security_level.authenticated(),
        ltk: bond.ltk.to_le_bytes(),
        irk: bond.identity.irk.map(|key| key.to_le_bytes()),
    }
}
pub fn decode(bond: Bond) -> BondInformation {
    BondInformation::new(
        Identity {
            bd_addr: BdAddr::new(bond.address),
            irk: bond.irk.map(IdentityResolvingKey::from_le_bytes),
        },
        LongTermKey::from_le_bytes(bond.ltk),
        if bond.authenticated {
            SecurityLevel::EncryptedAuthenticated
        } else {
            SecurityLevel::Encrypted
        },
        true,
    )
}
