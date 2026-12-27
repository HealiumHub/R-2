import { execFileSync, spawn } from 'node:child_process';
import { DomainError, type SandboxKind } from '@r2/core';
import { SecretScanner } from '@r2/policy';

export interface SandboxRunRequest {
  entrypoint: string[];
  workdir: string;
  read_only_mounts?: Array<{ host: string; container: string }>;
  writable_output_dir?: string;
  wall_timeout_ms: number;
  max_output_bytes: number;
  memory_limit_bytes: number;
  cpu_cores: number;
  allow_network: boolean;
  container_image?: string;
}

export interface SandboxRunOutcome {
  exit_code: number | null;
  timed_out: boolean;
  cancelled: boolean;
  termination_confirmed: boolean;
  stdout_redacted: string;
  stderr_redacted: string;
  process_identity: string | null;
}

export interface SandboxBackend {
  kind(): SandboxKind;
  isVerifiedIsolation(): boolean;
  probe(): Promise<string>;
  run(req: SandboxRunRequest, signal: AbortSignal, scanner: SecretScanner): Promise<SandboxRunOutcome>;
}

/** Supervised local subprocess runner (env-cleared process group; NOT verified unattended isolation, ADR-017). */
export class SupervisedLocalSandbox implements SandboxBackend {
  kind(): SandboxKind {
    return 'supervised_local';
  }
  isVerifiedIsolation(): boolean {
    return false;
  }
  async probe(): Promise<string> {
    return 'supervised_local (env-cleared process group; NOT verified unattended isolation)';
  }
  async run(req: SandboxRunRequest, signal: AbortSignal, scanner: SecretScanner): Promise<SandboxRunOutcome> {
    if (req.entrypoint.length === 0) throw new DomainError('validation_failed', 'empty sandbox entrypoint');
    const [cmd, ...args] = req.entrypoint;
    return new Promise<SandboxRunOutcome>((resolve, reject) => {
      const child = spawn(cmd!, args, {
        cwd: req.workdir,
        env: { PATH: '/usr/local/bin:/usr/bin:/bin', LC_ALL: 'C.UTF-8' }, // stripped ambient secrets!
        detached: process.platform !== 'win32',
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      const pid = child.pid ?? null;
      let stdout = '';
      let stderr = '';
      let timedOut = false;
      let cancelled = false;
      const killTree = () => {
        if (!pid) return;
        try {
          if (process.platform !== 'win32') process.kill(-pid, 'SIGKILL');
          else child.kill('SIGKILL');
        } catch {
          // already exited
        }
      };

      const timer = setTimeout(() => {
        timedOut = true;
        killTree();
      }, req.wall_timeout_ms);

      signal.addEventListener(
        'abort',
        () => {
          cancelled = true;
          killTree();
        },
        { once: true },
      );

      child.stdout.on('data', (chunk: Buffer) => {
        if (stdout.length < req.max_output_bytes) stdout += chunk.toString('utf8');
      });
      child.stderr.on('data', (chunk: Buffer) => {
        if (stderr.length < req.max_output_bytes) stderr += chunk.toString('utf8');
      });
      child.on('error', (err) => {
        clearTimeout(timer);
        reject(new DomainError('internal_error', `spawn sandbox failed: ${err.message}`));
      });
      child.on('close', (code) => {
        clearTimeout(timer);
        resolve({
          exit_code: code,
          timed_out: timedOut,
          cancelled,
          termination_confirmed: true,
          stdout_redacted: scanner.redact(stdout.slice(0, req.max_output_bytes)),
          stderr_redacted: scanner.redact(stderr.slice(0, req.max_output_bytes)),
          process_identity: pid ? `pid:${pid}` : null,
        });
      });
    });
  }
}

/** Hardened rootless container sandbox using Podman or Docker (§12.4, ADR-017). */
export class RootlessContainerSandbox implements SandboxBackend {
  private constructor(
    private readonly runtimeBin: string,
    private readonly verified: boolean,
  ) {}

  static detect(): RootlessContainerSandbox {
    for (const bin of ['podman', 'docker']) {
      try {
        execFileSync(bin, ['info'], { stdio: 'ignore' });
        return new RootlessContainerSandbox(bin, true);
      } catch {
        // try next
      }
    }
    return new RootlessContainerSandbox('docker', false);
  }

  kind(): SandboxKind {
    return 'rootless_container';
  }
  isVerifiedIsolation(): boolean {
    return this.verified;
  }
  async probe(): Promise<string> {
    if (!this.verified) {
      throw new DomainError(
        'isolation_required',
        'neither podman nor docker daemon is reachable; verified container isolation unavailable',
      );
    }
    return `rootless_container (${this.runtimeBin} daemon responsive; --network=none --read-only --cap-drop=ALL)`;
  }

  async run(req: SandboxRunRequest, signal: AbortSignal, scanner: SecretScanner): Promise<SandboxRunOutcome> {
    if (!this.verified) throw new DomainError('isolation_required', 'container runtime not verified');
    if (!req.container_image) throw new DomainError('validation_failed', 'container_image required');
    const args = [
      'run',
      '--rm',
      '--read-only',
      '--cap-drop=ALL',
      '--security-opt=no-new-privileges',
      `--memory=${Math.max(64 * 1024 * 1024, req.memory_limit_bytes)}`,
      `--cpus=${Math.max(1, req.cpu_cores)}`,
    ];
    if (!req.allow_network) args.push('--network=none');
    for (const m of req.read_only_mounts ?? []) args.push('-v', `${m.host}:${m.container}:ro`);
    if (req.writable_output_dir) args.push('-v', `${req.writable_output_dir}:/output:rw`);
    args.push(req.container_image, ...req.entrypoint);
    return new SupervisedLocalSandbox().run({ ...req, entrypoint: [this.runtimeBin, ...args] }, signal, scanner);
  }
}
