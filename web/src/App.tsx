import { Navigate, Route, Routes } from 'react-router';
import { useAccounts, useAutoOfflinePrefetch, useLiveEvents, useMe, useServiceWorkerNavigation, useStatus } from './hooks/data';
import { ComposeProvider } from './components/Compose';
import { allowNativeContextMenu } from './components/ContextMenu';
import { OAuthResult } from './components/OAuth';
import { OutboxPage, SnoozedPage } from './pages/Queues';
import { LoginPage, SetupPage } from './pages/AuthPages';
import { MailLayout } from './pages/MailLayout';
import { AddressesPage, SettingsPage } from './pages/Settings';
import { Onboarding } from './pages/Onboarding';
import { FullLoader } from './pages/Reader';
import { Backdrop } from './components/Backdrop';
import { TitleBar } from './components/Shell';
import { PrefsSync } from './components/PrefsSync';

function Home() {
  const { data: accounts, isLoading } = useAccounts();
  if (isLoading || !accounts) return <FullLoader />;
  if (accounts.length === 0) return <Navigate to="/welcome" replace />;
  const params = new URLSearchParams(window.location.search);
  return <Navigate to={`/mail/${accounts[0].id}/INBOX${params.get('compose') ? '?compose=1' : ''}`} replace />;
}

function Authed() {
  useLiveEvents(true);
  useAutoOfflinePrefetch(true);
  useServiceWorkerNavigation();
  return (
    <ComposeProvider>
      <PrefsSync />
      <OAuthResult />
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
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </ComposeProvider>
  );
}

function Screens() {
  const status = useStatus();
  const me = useMe();
  if (status.isLoading || me.isLoading) return <FullLoader />;
  if (status.data?.needs_setup) return <SetupPage />;
  if (!me.data) return <LoginPage />;
  return <Authed />;
}

export function App() {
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
