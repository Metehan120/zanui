use std::sync::Arc;

use log::warn;
use zeroize::Zeroize;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Token {
    root: String,
}

impl Token {
    pub fn new(token: String) -> Self {
        let ptr = token.as_ptr();
        if let Err(err) = region::lock(ptr, token.capacity()) {
            warn!("Cannot lock memory: {}", err)
        };

        Self { root: token }
    }

    pub fn as_str(&self) -> &str {
        &self.root
    }

    pub fn as_mut_string(&mut self) -> &mut String {
        &mut self.root
    }

    pub fn zeroize(&mut self) {
        self.root.zeroize();
    }
}

impl From<String> for Token {
    fn from(token: String) -> Self {
        Self::new(token)
    }
}

impl From<&str> for Token {
    fn from(token: &str) -> Self {
        Self::new(token.to_owned())
    }
}

impl std::ops::Deref for Token {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq<&str> for Token {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token([REDACTED])")
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        let ptr = self.root.as_ptr();
        if let Err(err) = unsafe { region::unlock(ptr, self.root.capacity()) } {
            warn!("Cannot unlock memory: {}", err)
        }

        self.zeroize();
    }
}

/// An immutable token shared between owners, zeroized when the last owner drops it.
#[derive(Clone, PartialEq, Eq)]
pub struct ArcToken(Arc<Token>);

impl ArcToken {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl From<Token> for ArcToken {
    fn from(token: Token) -> Self {
        Self(Arc::new(token))
    }
}

impl From<String> for ArcToken {
    fn from(token: String) -> Self {
        Token::from(token).into()
    }
}

impl From<&str> for ArcToken {
    fn from(token: &str) -> Self {
        Token::from(token).into()
    }
}

impl std::ops::Deref for ArcToken {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq<&str> for ArcToken {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl std::fmt::Debug for ArcToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ArcToken([REDACTED])")
    }
}
