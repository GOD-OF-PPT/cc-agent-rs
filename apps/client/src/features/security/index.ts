export { AppBiometricLockScreen, type AppBiometricLockScreenProps } from './AppBiometricLockScreen';
export {
  BiometricLockSettingsSection,
  type BiometricLockSettingsSectionProps,
} from './BiometricLockSettingsSection';
export {
  BIOMETRIC_LOCK_BROADCAST_CHANNEL,
  BIOMETRIC_LOCK_STORAGE_KEY,
  BIOMETRIC_LOCK_SYNC_EVENT,
  BIOMETRIC_LOCKED_STATE_KEY,
  broadcastBiometricLockedState,
  checkPlatformAuthenticatorSupported,
  clearBiometricLockConfig,
  clearLocalDeviceCacheForReset,
  defaultBiometricLockConfig,
  detectBiometricLabel,
  makeWebAuthnUnsupportedError,
  makeWebAuthnVerificationFailedError,
  readBiometricLockConfig,
  readBiometricLockedState,
  registerLocalBiometricCredential,
  subscribeBiometricCrossWindowSync,
  verifyLocalBiometricCredential,
  writeBiometricLockConfig,
  type BiometricAutoLockTimeoutSec,
  type BiometricCrossWindowUpdate,
  type BiometricLockConfig,
  type WebAuthnMockAdapter,
} from './biometricVault';
