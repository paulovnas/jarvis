import { z } from "zod";

export const resourceUpdateReviewSchema = z.object({
  resources: z.array(z.object({
    id: z.string(),
    kind: z.enum(["core", "skill"]),
    previousVersion: z.string().nullable(),
    expectedVersion: z.string().nullable(),
    installedVersion: z.string().nullable(),
    status: z.enum(["compatible", "attention", "not_updated", "unverified"]),
    checks: z.array(z.object({ label: z.string(), passed: z.boolean() })),
  })),
  analysis: z.object({
    verdict: z.enum(["compatible", "possible_jarvis_change", "inconclusive"]),
    summary: z.string(),
  }).nullable(),
  analysisUnavailable: z.boolean(),
});

export type ResourceUpdateReview = z.infer<typeof resourceUpdateReviewSchema>;
