import { useQuery } from '@tanstack/react-query';
import { api, type Rule, type Template, type Webhook } from '../lib/api';

export const useRules = () => useQuery({ queryKey: ['rules'], queryFn: () => api.get<Rule[]>('/rules') });
export const useTemplates = () => useQuery({ queryKey: ['templates'], queryFn: () => api.get<Template[]>('/templates'), staleTime: 60_000 });
export const useWebhooks = () => useQuery({ queryKey: ['webhooks'], queryFn: () => api.get<Webhook[]>('/webhooks') });

/** Plain text from HTML, collapsed whitespace — for previews / template names. */
export const stripHtml = (h: string) =>
  new DOMParser().parseFromString(h, 'text/html').body.textContent?.replace(/\s+/g, ' ').trim() ?? '';
