import React from 'react';
import ReactDOM from 'react-dom/client';
import { BrowserRouter } from 'react-router';
import { MantineProvider } from '@mantine/core';
import { Notifications } from '@mantine/notifications';
import { ModalsProvider } from '@mantine/modals';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';

import '@fontsource-variable/inter';
import '@mantine/core/styles.css';
import '@mantine/notifications/styles.css';
import '@mantine/tiptap/styles.css';
import './styles.css';
import './mail-ui.css';

import { theme } from './theme';
import { App } from './App';
import { ThemeColorSync } from './components/Shell';
import { ApiError } from './lib/api';
import { registerServiceWorker } from './lib/push';
import { isDesktopApp } from './lib/desktop';

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 20_000,
      refetchOnWindowFocus: true,
      refetchOnReconnect: true,
      retry: (count, err) => {
        if (typeof navigator !== 'undefined' && !navigator.onLine) return false;
        if (err instanceof TypeError) return false;
        return !(err instanceof ApiError && err.status < 500) && count < 2;
      },
    },
  },
});

if (isDesktopApp) {
  // the server is on this computer: nothing to cache, and notifications are native
} else if (import.meta.env.PROD) {
  registerServiceWorker();
} else if ('serviceWorker' in navigator) {
  // Vite HMR + an active SW fight; drop any leftover workers from prod testing
  navigator.serviceWorker.getRegistrations().then((regs) => regs.forEach((r) => r.unregister()));
}

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <MantineProvider theme={theme} defaultColorScheme="dark">
      <QueryClientProvider client={queryClient}>
        <ModalsProvider>
          <ThemeColorSync />
          <Notifications position="top-center" zIndex={4000} limit={3} autoClose={3500} />
          <BrowserRouter>
            <App />
          </BrowserRouter>
        </ModalsProvider>
      </QueryClientProvider>
    </MantineProvider>
  </React.StrictMode>,
);
