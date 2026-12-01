import { Navigate, Route, Routes, useLocation } from 'react-router';
import {
  useAccounts,
  useAutoOfflinePrefetch,
  useLiveEvents,
  useMe,
  useSeedFromCache,
  useServiceWorkerNavigation,
  useStatus,
} from './hooks/data';
import { ComposeProvider } from './components/Compose';
import { allowNativeContextMenu } from './components/ContextMenu';
import { OAuthResult } from './components/OAuth';
import { OutboxPage, SnoozedPage } from './pages/Queues';
import { InviteAcceptPage, LoginPage, SetupPage, VerifyEmailPage, VerifyGate } from './pages/AuthPages';
import { MailLayout } from './pages/MailLayout';
import { AddressesPage, SettingsPage } from './pages/Settings';
import { AdminPage } from './pages/Admin';
import { Onboarding } from './pages/Onboarding';
import { FullLoader } from './pages/Reader';
import { Backdrop } from './components/Backdrop';
import { TitleBar } from './components/Shell';
import { PrefsSync } from './components/PrefsSync';
import { useBrand } from './lib/brand';

function Home() {
  const { data: accounts, isLoading } = useAccounts();
  if (isLoading && !accounts) return <FullLoader />;
  if (!accounts) return <FullLoader />;
  if (accounts.length === 0) return <Navigate to="/welcome" replace />;
  const params = new URLSearchParams(window.location.search);
  return <Navigate to={`/mail/${accounts[0].id}/INBOX${params.get('compose') ? '?compose=1' : ''}`} replace />;
}

function TwoFaGate({ children }: { children: React.ReactNode }) {
  const { data: me } = useMe();
  const { pathname } = useLocation();
  if (!me?.requires_2fa_setup) return children;
  const allowed =
    pathname === '/settings' ||
    pathname.startsWith('/settings/security') ||
    pathname.startsWith('/admin');
  if (!allowed) return <Navigate to="/settings/security" replace />;
  return children;
}

function Authed() {
  useLiveEvents(true);
  useAutoOfflinePrefetch(true);
  useServiceWorkerNavigation();
  return (
    <ComposeProvider>
      <PrefsSync />
      <OAuthResult />
      <VerifyGate>
        <TwoFaGate>
          <Routes>
            <Route path="/" element={<Home />} />
            <Route path="/welcome" element={<Onboarding />} />
            <Route path="/mail/:accountId/:folder" element={<MailLayout />} />
            <Route path="/mail/:accountId/:folder/:uid" element={<MailLayout />} />
            <Route path="/addresses" element={<AddressesPage />} />
            <Route path="/outbox" element={<OutboxPage />} />
            <Route path="/snoozed" element={<SnoozedPage />} />
            <Route path="/settings" element={<SettingsPage />} />
            <Route path="/settings/:tab" element={<SettingsPage />} />
            <Route path="/admin" element={<AdminPage />} />
            <Route path="/admin/:section" element={<AdminPage />} />
            <Route path="/admin/:section/:id" element={<AdminPage />} />
            <Route path="*" element={<Navigate to="/" replace />} />
          </Routes>
        </TwoFaGate>
      </VerifyGate>
    </ComposeProvider>
  );
}

function PublicAuthRoutes() {
  return (
    <Routes>
      <Route path="/invite/:token" element={<InviteAcceptPage />} />
      <Route path="/verify/:token" element={<VerifyEmailPage />} />
      <Route path="*" element={<LoginPage />} />
    </Routes>
  );
}

function Screens() {
  useSeedFromCache();
  const status = useStatus();
  const me = useMe();
  const { pathname } = useLocation();
  // keep showing the last known session while offline instead of bouncing to login
  if ((status.isLoading && !status.data) || (me.isLoading && me.data === undefined)) return <FullLoader />;
  if (status.data?.needs_setup) return <SetupPage />;
  // invite / verify links work signed-out
  if (!me.data) {
    if (pathname.startsWith('/invite/') || pathname.startsWith('/verify/')) return <PublicAuthRoutes />;
    return <LoginPage />;
  }
  return <Authed />;
}

export function App() {
  useBrand();
  return (
    <>
      <Backdrop />
      <TitleBar />
      <div
        className="pm-app"
        onContextMenu={(e) => {
          if (!allowNativeContextMenu(e.target)) e.preventDefault();
        }}
      >
        <Screens />
      </div>
    </>
  );
}
