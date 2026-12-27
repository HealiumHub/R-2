import http from 'node:http';
import { DomainError, type R2Event, type RightsDecision } from '@r2/core';
import { type CommandEnvelope, PROTOCOL_VERSION } from '@r2/protocol';
import type { AuthTokenRecord } from '@r2/store';
import type { Coordinator } from './coordinator.js';

/**
 * Profile B Team Coordinator HTTP + SSE Server (§3.3, §18.3, DEC-006v2).
 * Derives verified actor identity strictly from SHA-256-hashed bearer tokens on the server.
 */
export function createTeamHttpServer(coordinator: Coordinator): http.Server {
  return http.createServer(async (req, res) => {
    const url = new URL(req.url ?? '/', 'http://localhost');
    const method = req.method ?? 'GET';

    if (method === 'GET' && url.pathname === '/v1/health') {
      return sendJson(res, 200, { status: 'ok', protocol_version: PROTOCOL_VERSION });
    }

    let auth: AuthTokenRecord;
    try {
      const hdr = req.headers.authorization;
      if (!hdr || !hdr.startsWith('Bearer ')) {
        return sendJson(res, 401, {
          error_code: 'permission_denied',
          message: 'missing Authorization: Bearer <token>',
        });
      }
      auth = coordinator.store.verifyBearerToken(hdr.slice(7), coordinator.clock.nowIso());
    } catch (err) {
      return sendJson(res, 401, {
        error_code: err instanceof DomainError ? err.code : 'permission_denied',
        message: err instanceof Error ? err.message : String(err),
      });
    }

    const snapMatch = /^\/v1\/projects\/([^/]+)\/snapshot$/.exec(url.pathname);
    if (method === 'GET' && snapMatch) {
      const pid = decodeURIComponent(snapMatch[1]!);
      if (auth.project_id !== pid) return sendJson(res, 403, { error_code: 'permission_denied', message: 'cross-project token rejected' });
      try {
        return sendJson(res, 200, coordinator.getSnapshot(pid));
      } catch (err) {
        return sendJson(res, 404, { error_code: 'not_found', message: String(err) });
      }
    }

    const cmdMatch = /^\/v1\/projects\/([^/]+)\/commands$/.exec(url.pathname);
    if (method === 'POST' && cmdMatch) {
      const pid = decodeURIComponent(cmdMatch[1]!);
      if (auth.project_id !== pid) return sendJson(res, 403, { error_code: 'permission_denied', message: 'cross-project token rejected' });
      try {
        const body = JSON.parse(await readBody(req)) as CommandEnvelope;
        body.project_id = pid;
        const cmdResp = coordinator.handleCommand({ kind: auth.actor_kind, id: auth.actor_id }, body);
        const status = cmdResp.ok
          ? 200
          : cmdResp.error_code === 'permission_denied' || cmdResp.error_code === 'rights_denied'
            ? 403
            : cmdResp.error_code === 'not_found'
              ? 404
              : cmdResp.error_code === 'conflict' || cmdResp.error_code === 'stale_revision'
                ? 409
                : 400;
        return sendJson(res, status, cmdResp);
      } catch (err) {
        return sendJson(res, 400, { error_code: 'validation_failed', message: String(err) });
      }
    }

    const sseMatch = /^\/v1\/projects\/([^/]+)\/events$/.exec(url.pathname);
    if (method === 'GET' && sseMatch) {
      const pid = decodeURIComponent(sseMatch[1]!);
      if (auth.project_id !== pid) return sendJson(res, 403, { error_code: 'permission_denied', message: 'cross-project SSE denied' });
      const after = Number(url.searchParams.get('after') ?? '0') || 0;
      res.writeHead(200, {
        'content-type': 'text/event-stream',
        'cache-control': 'no-cache',
        connection: 'keep-alive',
      });
      const replay = coordinator.store.listEventsAfter(pid, after, 500);
      let lastSeq = after;
      for (const ev of replay) {
        res.write(`id: ${ev.sequence}\ndata: ${JSON.stringify(ev)}\n\n`);
        lastSeq = ev.sequence;
      }
      const onEvent = (ev: R2Event) => {
        if (ev.project_id === pid && ev.sequence > lastSeq) {
          lastSeq = ev.sequence;
          res.write(`id: ${ev.sequence}\ndata: ${JSON.stringify(ev)}\n\n`);
        }
      };
      coordinator.events.on('event', onEvent);
      req.on('close', () => coordinator.events.off('event', onEvent));
      return;
    }

    if (method === 'POST' && url.pathname === '/v1/artifacts/stage') {
      try {
        const body = JSON.parse(await readBody(req)) as {
          project_id: string;
          media_type: string;
          expected_sha256?: string | null;
          rights: RightsDecision;
          content_utf8: string;
        };
        if (auth.project_id !== body.project_id) {
          return sendJson(res, 403, { error_code: 'permission_denied', message: 'project mismatch' });
        }
        const manifest = coordinator.cas.stageAndCommit(
          {
            project_id: body.project_id,
            owner_member_id: auth.actor_id,
            producer_attempt_id: null,
            media_type: body.media_type,
            expected_sha256: body.expected_sha256 ?? null,
            input_lineage: [],
            rights: body.rights,
            bytes: Buffer.from(body.content_utf8, 'utf8'),
            now: coordinator.clock.nowIso(),
          },
          coordinator.scanner,
        );
        return sendJson(res, 200, manifest);
      } catch (err) {
        return sendJson(res, 400, {
          error_code: err instanceof DomainError ? err.code : 'validation_failed',
          message: err instanceof Error ? err.message : String(err),
        });
      }
    }

    const artMatch = /^\/v1\/artifacts\/([^/]+)$/.exec(url.pathname);
    if (method === 'GET' && artMatch) {
      try {
        const { manifest, bytes } = coordinator.cas.readAuthorized(
          decodeURIComponent(artMatch[1]!),
          auth.actor_id,
          'local_read',
        );
        return sendJson(res, 200, { manifest, content_utf8: bytes.toString('utf8') });
      } catch (err) {
        return sendJson(res, 403, {
          error_code: err instanceof DomainError ? err.code : 'rights_denied',
          message: err instanceof Error ? err.message : String(err),
        });
      }
    }

    sendJson(res, 404, { error_code: 'not_found', message: `${method} ${url.pathname}` });
  });
}

function sendJson(res: http.ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'content-type': 'application/json' });
  res.end(JSON.stringify(body));
}

function readBody(req: http.IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    let size = 0;
    req.on('data', (c: Buffer) => {
      size += c.byteLength;
      if (size > 4 * 1024 * 1024) {
        reject(new DomainError('validation_failed', 'HTTP body exceeded 4 MiB'));
        req.destroy();
        return;
      }
      chunks.push(c);
    });
    req.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
    req.on('error', reject);
  });
}
