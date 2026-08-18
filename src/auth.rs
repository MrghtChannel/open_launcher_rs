use std::fmt;
use uuid::Uuid;

#[derive(Debug)]
pub enum AuthError {
    InvalidUuid(String),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUuid(s) => write!(f, "invalid UUID: \"{}\"", s),
        }
    }
}

impl std::error::Error for AuthError {}

#[derive(Debug)]
pub struct Auth {
    pub username: String,
    pub uuid: String,
    pub access_token: String,
    pub user_type: String,
    pub user_properties: String,
}

impl Auth {
    pub fn new(
        username: impl Into<String>,
        uuid: impl Into<String>,
        access_token: impl Into<String>,
        user_type: impl Into<String>,
        user_properties: impl Into<String>,
    ) -> Result<Self, AuthError> {
        let uuid = uuid.into();

        let parsed = Uuid::parse_str(&uuid)
            .map_err(|_| AuthError::InvalidUuid(uuid.clone()))?;

        Ok(Self {
            username: username.into(),
            uuid: parsed.simple().to_string(),
            access_token: access_token.into(),
            user_type: user_type.into(),
            user_properties: user_properties.into(),
        })
    }
}

impl Default for Auth {
    fn default() -> Self {
        Self {
            username: "Player".to_string(),
            uuid: "636da1d35e803b00aae0fcd8333f9234".to_string(),
            access_token: "636da1d35e803b00aae0fcd8333f9234".to_string(),
            user_type: "mojang".to_string(),
            user_properties: "{}".to_string(),
        }
    }
}

pub struct OfflineAuth;

impl OfflineAuth {
    pub fn new(username: &str) -> Auth {
        let mut uuid = md5::compute(username.as_bytes());
        uuid[6] &= 0x0f;
        uuid[6] |= 0x30;
        uuid[8] &= 0x3f;
        uuid[8] |= 0x80;
        let uuid = uuid
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect::<String>();

        Auth {
            username: username.to_string(),
            uuid: uuid.clone(),
            access_token: uuid,
            user_type: "mojang".to_string(),
            user_properties: "{}".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auth_new_valid_dashed_uuid() {
        let auth = Auth::new(
            "Player",
            "550e8400-e29b-41d4-a716-446655440000",
            "token",
            "mojang",
            "{}",
        )
        .unwrap();
        assert_eq!(auth.username, "Player");
        assert_eq!(auth.uuid, "550e8400e29b41d4a716446655440000");
        assert_eq!(auth.access_token, "token");
    }

    #[test]
    fn test_auth_new_valid_undashed_uuid() {
        let auth = Auth::new(
            "Player",
            "550e8400e29b41d4a716446655440000",
            "token",
            "mojang",
            "{}",
        )
        .unwrap();
        assert_eq!(auth.uuid, "550e8400e29b41d4a716446655440000");
    }

    #[test]
    fn test_auth_new_invalid_uuid() {
        let result = Auth::new("Player", "not-a-uuid", "token", "mojang", "{}");
        assert!(result.is_err());
        match result.unwrap_err() {
            AuthError::InvalidUuid(s) => assert_eq!(s, "not-a-uuid"),
        }
    }

    #[test]
    fn test_auth_new_empty_uuid() {
        let result = Auth::new("Player", "", "token", "mojang", "{}");
        assert!(result.is_err());
    }

    #[test]
    fn test_offline_auth_produces_valid_uuid() {
        let auth = OfflineAuth::new("TestPlayer");
        assert_eq!(auth.uuid.len(), 32, "UUID must be 32 hex chars");
        assert!(auth.uuid.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(auth.username, "TestPlayer");
        assert_eq!(auth.user_type, "mojang");
    }

    #[test]
    fn test_offline_auth_deterministic() {
        let a = OfflineAuth::new("Steve");
        let b = OfflineAuth::new("Steve");
        assert_eq!(a.uuid, b.uuid);
    }

    #[test]
    fn test_offline_auth_different_names() {
        let a = OfflineAuth::new("Steve");
        let b = OfflineAuth::new("Alex");
        assert_ne!(a.uuid, b.uuid);
    }
}
