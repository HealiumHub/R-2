import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import readline from 'node:readline';
import { DomainError } from '@r2/core';
import {
  decodeNdjsonFrame,
  encodeNdjsonFrame,
  type IpcRequest,
  type IpcResponse,
  PROTOCOL_VERSION,
} from '@r2/protocol';
import type { Coordinator } from './coordinator.js';

/** Owner-only (0600) Unix-domain socket local daemon server (DEC-005, §3.5). */
export class LocalIpcServer {
  private server: net.Server | null = null;

  constructor(
    private readonly socketPath: string,
    private readonly coordinator: Coordinator,
  ) {}

  async start(): Promise<void> {
    fs.mkdirSync(path.dirname(this.socketPath), { recursive: true });
    if (fs.existsSync(this.socketPath)) fs.rmSync(this.socketPath, { force: true });

    await new Promise<void>((resolve, reject) => {
      const srv = net.createServer((socket) => {
        const rl = readline.createInterface({ input: socket });
        rl.on('line', (line) => {
          let resp: IpcResponse;
          try {
            const req = decodeNdjsonFrame<IpcRequest>(line);
            resp = this.handleRequest(req);
            if (req.op === 'shutdown') {
              socket.write(encodeNdjsonFrame(resp), () => {
                void this.close();
              });
              return;
            }
          } catch (err) {
            const code = err instanceof DomainError ? err.code : 'internal_error';
            resp = { kind: 'error', code, message: err instanceof Error ? err.message : String(err) };
          }
          socket.write(encodeNdjsonFrame(resp));
        });
      });
      srv.on('error', reject);
      srv.listen(this.socketPath, () => {
        try {
          fs.chmodSync(this.socketPath, 0o600);
        } catch {
          // ignore on non-POSIX
        }
        this.server = srv;
        resolve();
      });
    });
  }

  private handleRequest(req: IpcRequest): IpcResponse {
    switch (req.op) {
      case 'ping':
        return { kind: 'pong', protocol_version: PROTOCOL_VERSION };
      case 'list_projects':
        return { kind: 'projects', projects: this.coordinator.store.listProjects() };
      case 'get_snapshot':
        return { kind: 'snapshot', snapshot: this.coordinator.getSnapshot(req.project_id) };
      case 'submit_command':
        return { kind: 'command', response: this.coordinator.handleCommand(req.actor, req.envelope) };
      case 'poll_events':
        return {
          kind: 'events',
          events: this.coordinator.store.listEventsAfter(req.project_id, req.after_sequence, Math.min(200, req.limit)),
          latest_cursor: this.coordinator.store.latestEventSequence(req.project_id),
        };
      case 'shutdown':
        return { kind: 'shutting_down' };
    }
  }

  async close(): Promise<void> {
    if (!this.server) return;
    const srv = this.server;
    this.server = null;
    await new Promise<void>((resolve) => srv.close(() => resolve()));
    if (fs.existsSync(this.socketPath)) fs.rmSync(this.socketPath, { force: true });
  }
}

export class LocalIpcClient {
  constructor(private readonly socketPath: string) {}

  send(req: IpcRequest): Promise<IpcResponse> {
    return new Promise<IpcResponse>((resolve, reject) => {
      const sock = net.createConnection(this.socketPath);
      sock.on('error', (err) => {
        reject(new DomainError('not_found', `failed to connect to r2d socket ${this.socketPath}: ${err.message}`));
      });
      const rl = readline.createInterface({ input: sock });
      rl.once('line', (line) => {
        rl.close();
        sock.end();
        try {
          resolve(decodeNdjsonFrame<IpcResponse>(line));
        } catch (e) {
          reject(e);
        }
      });
      sock.write(encodeNdjsonFrame(req));
    });
  }
}
