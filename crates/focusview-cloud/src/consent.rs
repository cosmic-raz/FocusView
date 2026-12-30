use crate::*;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

/// Frozen request review. The hash covers the full wire payload, destination,
/// model, instructions, tool schemas, prior context and exact attachment bytes.
/// Changing any of them requires a fresh review; a grant is single use.
pub struct Review {
    digest: [u8; 32],
    created: Instant,
    pub provider: Provider,
    pub operation: Operation,
    pub destination: String,
    pub payload_bytes: usize,
    pub attachment_bytes: usize,
}
pub struct Grant {
    digest: [u8; 32],
    created: Instant,
}
impl Review {
    pub fn new(request: &WireRequest) -> Self {
        Self {
            digest: digest(request),
            created: Instant::now(),
            provider: request.provider,
            operation: request.operation,
            destination: request.url.clone(),
            payload_bytes: request.body.len(),
            attachment_bytes: request.attachment_bytes,
        }
    }
    /// Host calls only for an explicit affirmative choice in the review UI.
    /// This is a same-process intent boundary, not authentication/sandboxing.
    pub fn approve(self, include_image: bool) -> Result<Grant> {
        if self.attachment_bytes > 0 && !include_image {
            return Err(Error::ConsentRequired);
        }
        if self.created.elapsed() > Duration::from_secs(120) {
            return Err(Error::ConsentExpired);
        }
        Ok(Grant {
            digest: self.digest,
            created: self.created,
        })
    }
}
impl Grant {
    pub(crate) fn consume(self, request: &WireRequest) -> Result<()> {
        self.validate(request)
    }
    /// Hosts can reject a changed/expired intent before looking up credentials.
    /// The actual send still consumes and revalidates this non-cloneable grant.
    pub fn validate(&self, request: &WireRequest) -> Result<()> {
        if self.created.elapsed() > Duration::from_secs(120) {
            return Err(Error::ConsentExpired);
        }
        if digest(request) != self.digest {
            return Err(Error::ConsentMismatch);
        }
        Ok(())
    }
}
fn digest(request: &WireRequest) -> [u8; 32] {
    let mut digest = Sha256::new();
    for bytes in [
        request.provider.profile().name.as_bytes(),
        request.method.as_bytes(),
        request.url.as_bytes(),
        request.body.as_slice(),
        request.content_type.as_bytes(),
    ] {
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    digest.update([u8::from(request.streaming)]);
    digest.update([request.operation as u8]);
    digest.update((request.response_limit as u64).to_le_bytes());
    digest.update(request.timeout_seconds.to_le_bytes());
    digest.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_reviews_and_grants_cannot_be_used() {
        let wire = crate::models::build(Provider::OpenAI);
        let mut review = Review::new(&wire);
        review.created -= Duration::from_secs(121);
        assert_eq!(review.approve(false).err().map(|_| ()), Some(()));
        let mut grant = Review::new(&wire).approve(false).unwrap();
        grant.created -= Duration::from_secs(121);
        assert_eq!(grant.consume(&wire), Err(Error::ConsentExpired));
    }
    #[test]
    fn grants_bind_destination_body_operation_and_limits() {
        let mut wire = crate::models::build(Provider::OpenAI);
        let grant = Review::new(&wire).approve(false).unwrap();
        wire.url.push_str("?changed=1");
        assert_eq!(grant.consume(&wire), Err(Error::ConsentMismatch));
        let grant = Review::new(&wire).approve(false).unwrap();
        wire.body.push(0);
        assert_eq!(grant.consume(&wire), Err(Error::ConsentMismatch));
        let grant = Review::new(&wire).approve(false).unwrap();
        wire.operation = Operation::Images;
        assert_eq!(grant.consume(&wire), Err(Error::ConsentMismatch));
        let grant = Review::new(&wire).approve(false).unwrap();
        wire.response_limit += 1;
        assert_eq!(grant.consume(&wire), Err(Error::ConsentMismatch));
    }
}
