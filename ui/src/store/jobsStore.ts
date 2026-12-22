import { create } from 'zustand';
import { api, toApiError } from '../api/commands';
import type { JobDto } from '../api/types';

/** Job events are the only source of job state (DESIGN.md 4.12.3 / 2.9.8). */
interface JobsState {
  jobs: Record<number, JobDto>;
  loading: boolean;
  error: string | null;
  applyJob: (job: JobDto) => void;
  loadJobs: () => Promise<void>;
  cancelJob: (id: number) => Promise<void>;
  clearFinished: () => void;
}

export function isActiveJob(job: JobDto): boolean {
  return job.status === 'queued' || job.status === 'running';
}

export const useJobsStore = create<JobsState>((set, get) => ({
  jobs: {},
  loading: false,
  error: null,

  applyJob: (job) => {
    set((state) => ({ jobs: { ...state.jobs, [job.id]: job } }));
  },

  loadJobs: async () => {
    set({ loading: true, error: null });
    try {
      const jobs = await api.dispatch({ type: 'jobsList' });
      if (!Array.isArray(jobs)) {
        throw { code: 'jobs.invalid', messageKey: 'jobs.unavailable' };
      }
      const map: Record<number, JobDto> = {};
      for (const job of jobs) map[job.id] = job;
      // Server list wins; live events keep streaming afterwards.
      set({ jobs: map, loading: false });
    } catch (error) {
      const apiError = toApiError(error);
      set({ loading: false, error: apiError.messageKey });
    }
  },

  cancelJob: async (id) => {
    try {
      await api.dispatch({ type: 'jobCancel', id });
    } catch (error) {
      const apiError = toApiError(error);
      set({ error: apiError.messageKey });
    }
  },

  clearFinished: () => {
    const next: Record<number, JobDto> = {};
    for (const [id, job] of Object.entries(get().jobs)) {
      if (isActiveJob(job)) next[Number(id)] = job;
    }
    set({ jobs: next });
  },
}));
