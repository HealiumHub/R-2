export type ErrorCode =
  | 'stale_revision'
  | 'permission_denied'
  | 'approval_required'
  | 'budget_exceeded'
  | 'budget_unknown'
  | 'invalid_transition'
  | 'lease_expired'
  | 'not_found'
  | 'conflict'
  | 'unsupported_schema'
  | 'retry_later'
  | 'validation_failed'
  | 'rights_denied'
  | 'security_violation'
  | 'isolation_required'
  | 'review_blocked'
  | 'dispatch_stopped'
  | 'internal_error';

export class DomainError extends Error {
  public readonly code: ErrorCode;
  constructor(code: ErrorCode, message: string) {
    super(message);
    this.name = 'DomainError';
    this.code = code;
  }
}
