import { QueryClient } from "@tanstack/react-query";

export function createQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: {
        // Rust's HttpClient already retries GETs with exponential backoff.
        retry: false,
        refetchOnWindowFocus: false,
      },
      mutations: {
        // Order-changing mutations must never retry automatically (CLAUDE.md rule 5).
        retry: false,
      },
    },
  });
}

export const queryClient = createQueryClient();
