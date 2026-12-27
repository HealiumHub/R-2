import yaml from 'js-yaml';
import { z } from 'zod';
import { DomainError } from './error.js';

export const CURRENT_SCHEMA_VERSION = 1;

const nonNegInt = z.number().int().min(0);

export const ProjectConfigSchema = z
  .object({
    schema_version: z.number().int(),
    project: z
      .object({
        id: z.string().min(1),
        name: z.string().min(1),
        common_branch: z.string().min(1).default('main'),
        visibility: z.enum(['private', 'internal', 'public']).default('private'),
      })
      .strict(),
    sprint: z
      .object({
        deadline_utc: z.string().min(1),
        submission_reserve_minutes: nonNegInt.default(480),
        max_parallel_tasks: z.number().int().min(1).default(4),
      })
      .strict(),
    policy: z
      .object({
        require_human_for: z
          .array(z.string())
          .default([
            'change_spec',
            'select_hypothesis',
            'approve_confirmatory_protocol',
            'modify_budget',
            'enable_sleep',
            'promote_claim',
            'export_restricted_artifact',
            'merge_or_submit',
          ]),
        max_unreviewed_critical_packets_per_member: z.number().int().min(1).default(1),
        max_unreviewed_standard_packets_per_member: z.number().int().min(1).default(3),
        unknown_budget_policy: z.enum(['block_unattended', 'block_all']).default('block_unattended'),
        allow_external_submission: z.boolean().default(false),
      })
      .strict()
      .default({
        require_human_for: [
          'change_spec',
          'select_hypothesis',
          'approve_confirmatory_protocol',
          'modify_budget',
          'enable_sleep',
          'promote_claim',
          'export_restricted_artifact',
          'merge_or_submit',
        ],
        max_unreviewed_critical_packets_per_member: 1,
        max_unreviewed_standard_packets_per_member: 3,
        unknown_budget_policy: 'block_unattended',
        allow_external_submission: false,
      }),
    budget: z
      .object({
        project_cost_usd_micros: nonNegInt.nullable().optional(),
        gpu_seconds: nonNegInt.nullable().optional(),
        cpu_seconds: nonNegInt.nullable().optional(),
        review_minutes: nonNegInt.nullable().optional(),
      })
      .strict()
      .default({}),
    research_taste: z
      .object({
        prefer: z.array(z.string()).default([]),
        avoid: z.array(z.string()).default([]),
        communication: z
          .object({
            language: z.string().default('en'),
            plain_english_first: z.boolean().default(true),
            default_review_minutes: z.number().int().min(1).default(3),
            maximum_summary_bullets: z.number().int().min(1).default(5),
          })
          .strict()
          .default({
            language: 'en',
            plain_english_first: true,
            default_review_minutes: 3,
            maximum_summary_bullets: 5,
          }),
      })
      .strict()
      .default({
        prefer: [],
        avoid: [],
        communication: {
          language: 'en',
          plain_english_first: true,
          default_review_minutes: 3,
          maximum_summary_bullets: 5,
        },
      }),
    literature: z
      .object({
        providers: z
          .array(z.string())
          .default(['arxiv', 'semantic_scholar', 'crossref', 'unpaywall', 'user_upload']),
        full_text_first: z.boolean().default(true),
        restricted_content_default: z
          .enum(['deny_external_processing', 'require_explicit_rights_review'])
          .default('deny_external_processing'),
      })
      .strict()
      .default({
        providers: ['arxiv', 'semantic_scholar', 'crossref', 'unpaywall', 'user_upload'],
        full_text_first: true,
        restricted_content_default: 'deny_external_processing',
      }),
    execution: z
      .object({
        network_default: z.enum(['deny', 'allow_approved_egress']).default('deny'),
        max_retries: nonNegInt.default(1),
        max_task_wall_seconds: z.number().int().min(1).default(3600),
        allow_unattended_without_verified_isolation: z.boolean().default(false),
      })
      .strict()
      .default({
        network_default: 'deny',
        max_retries: 1,
        max_task_wall_seconds: 3600,
        allow_unattended_without_verified_isolation: false,
      }),
    extensions: z.record(z.string(), z.unknown()).default({}),
  })
  .strict();

export type ProjectConfig = z.infer<typeof ProjectConfigSchema>;

export function conservativeProjectConfig(
  projectId: string,
  name: string,
  deadlineUtc: string,
): ProjectConfig {
  return validateProjectConfig({
    schema_version: CURRENT_SCHEMA_VERSION,
    project: { id: projectId, name, common_branch: 'main', visibility: 'private' },
    sprint: { deadline_utc: deadlineUtc, submission_reserve_minutes: 480, max_parallel_tasks: 4 },
    policy: {
      require_human_for: [
        'change_spec',
        'select_hypothesis',
        'approve_confirmatory_protocol',
        'modify_budget',
        'enable_sleep',
        'promote_claim',
        'export_restricted_artifact',
        'merge_or_submit',
      ],
      max_unreviewed_critical_packets_per_member: 1,
      max_unreviewed_standard_packets_per_member: 3,
      unknown_budget_policy: 'block_unattended',
      allow_external_submission: false,
    },
    budget: {}, // Explicitly unset until human authorizes (§6.3)
    research_taste: {
      prefer: [
        'principled lightweight methods',
        'reproducible baselines',
        'clear failure analysis',
      ],
      avoid: ['expensive unmotivated search', 'arbitrary metric selection'],
      communication: {
        language: 'en',
        plain_english_first: true,
        default_review_minutes: 3,
        maximum_summary_bullets: 5,
      },
    },
    literature: {
      providers: ['arxiv', 'semantic_scholar', 'crossref', 'unpaywall', 'user_upload'],
      full_text_first: true,
      restricted_content_default: 'deny_external_processing',
    },
    execution: {
      network_default: 'deny',
      max_retries: 1,
      max_task_wall_seconds: 3600,
      allow_unattended_without_verified_isolation: false,
    },
    extensions: {},
  });
}

export function validateProjectConfig(raw: unknown): ProjectConfig {
  const parsed = ProjectConfigSchema.safeParse(raw);
  if (!parsed.success) {
    throw new DomainError('validation_failed', `invalid r2.yaml: ${parsed.error.message}`);
  }
  const cfg = parsed.data;
  if (cfg.schema_version !== CURRENT_SCHEMA_VERSION) {
    throw new DomainError(
      'unsupported_schema',
      `unsupported schema_version ${cfg.schema_version}`,
    );
  }
  // Scientific constitution guard (§11.5): research taste cannot override INV-08.
  for (const pref of cfg.research_taste.prefer) {
    const lower = pref.toLowerCase();
    if (
      lower.includes('hide negative') ||
      lower.includes('omit negative') ||
      lower.includes('only positive results') ||
      lower.includes('drop contradictory')
    ) {
      throw new DomainError(
        'validation_failed',
        `research_taste.prefer violates scientific constitution (INV-08): '${pref}'`,
      );
    }
  }
  return cfg;
}

export function parseProjectConfigYaml(yamlStr: string): ProjectConfig {
  let raw: unknown;
  try {
    raw = yaml.load(yamlStr);
  } catch (e) {
    throw new DomainError('validation_failed', `YAML parse error: ${String(e)}`);
  }
  return validateProjectConfig(raw);
}

export function stringifyProjectConfigYaml(cfg: ProjectConfig): string {
  return yaml.dump(cfg, { noRefs: true, lineWidth: 100 });
}
