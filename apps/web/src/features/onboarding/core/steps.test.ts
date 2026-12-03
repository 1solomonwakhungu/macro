import { describe, expect, it } from 'vitest';
import { canBypassOnboarding, isMacroStaffEmail } from './staff';
import { restoreOnboardingStep } from './steps';

describe('onboarding resume', () => {
  it.each([
    ['email', 'work'],
    ['connect-linear', 'tools'],
    ['building', 'team'],
    ['summary', 'team'],
    ['plan', 'team'],
    ['personal', 'personal'],
    ['team', 'team'],
  ])('migrates %s to %s', (saved, expected) => {
    expect(restoreOnboardingStep(saved)).toBe(expected);
  });
  it.each([undefined, null, {}, 17, 'unknown'])(
    'starts safely for invalid saved steps',
    (saved) => {
      expect(restoreOnboardingStep(saved)).toBe('welcome');
    }
  );

  it('opens a valid step link when nothing is saved', () => {
    expect(restoreOnboardingStep(undefined, 'team')).toBe('team');
    expect(restoreOnboardingStep(undefined, 'work')).toBe('work');
  });

  it('ignores an unknown step link', () => {
    expect(restoreOnboardingStep(undefined, 'nope')).toBe('welcome');
    expect(restoreOnboardingStep(undefined, 'email')).toBe('welcome');
    expect(restoreOnboardingStep(undefined, 'building')).toBe('welcome');
    expect(restoreOnboardingStep(undefined, 'plan')).toBe('welcome');
  });

  it('prefers saved progress over the step link', () => {
    expect(restoreOnboardingStep('team', 'work')).toBe('team');
    expect(restoreOnboardingStep('email', 'team')).toBe('work');
  });
});

const testMailbox = 'onboarding-test@';

describe('canBypassOnboarding', () => {
  it('shows Bypass for @macro.com accounts', () => {
    expect(canBypassOnboarding(`${testMailbox}macro.com`)).toBe(true);
    expect(canBypassOnboarding(`${testMailbox.toUpperCase()}Macro.com`)).toBe(
      true
    );
    expect(canBypassOnboarding(`  ${testMailbox}macro.com  `)).toBe(true);
  });

  it('hides Bypass from everyone else', () => {
    expect(canBypassOnboarding('test-user@example.com')).toBe(false);
    expect(canBypassOnboarding(`${testMailbox}notmacro.com`)).toBe(false);
    expect(canBypassOnboarding(undefined)).toBe(false);
    expect(canBypassOnboarding('not-an-email')).toBe(false);
  });
});

describe('isMacroStaffEmail', () => {
  it('matches only the macro.com domain', () => {
    expect(isMacroStaffEmail(`${testMailbox}macro.com`)).toBe(true);
    expect(isMacroStaffEmail(`${testMailbox}MACRO.com`)).toBe(true);
    expect(isMacroStaffEmail(`${testMailbox}sub.macro.com`)).toBe(false);
    expect(isMacroStaffEmail('test-user@example.com')).toBe(false);
  });
});
