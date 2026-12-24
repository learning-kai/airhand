#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#include <stdbool.h>

static id attribute(AXUIElementRef element, CFStringRef name) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, name, &value) != kAXErrorSuccess) return nil;
    return CFBridgingRelease(value);
}

static bool screenLocked(void) {
    NSDictionary *session = CFBridgingRelease(CGSessionCopyCurrentDictionary());
    return [session[@"CGSSessionScreenIsLocked"] boolValue];
}

bool yunshu_text_input_focused(void) {
    @autoreleasepool {
        if (screenLocked() || !AXIsProcessTrusted()) return false;
        id system = CFBridgingRelease(AXUIElementCreateSystemWide());
        AXUIElementSetMessagingTimeout((__bridge AXUIElementRef)system, 0.2f);
        id field = attribute((__bridge AXUIElementRef)system, kAXFocusedUIElementAttribute);
        if (!field || CFGetTypeID((__bridge CFTypeRef)field) != AXUIElementGetTypeID()) return false;
        AXUIElementRef element = (__bridge AXUIElementRef)field;
        NSString *role = attribute(element, kAXRoleAttribute);
        NSString *subrole = attribute(element, kAXSubroleAttribute);
        if ([subrole isEqualToString:(__bridge NSString *)kAXSecureTextFieldSubrole]) return true;
        id axEditable = attribute(element, CFSTR("AXEditable"));
        if ([axEditable respondsToSelector:@selector(boolValue)] && [axEditable boolValue]) return true;
        if (![role isEqualToString:(__bridge NSString *)kAXTextFieldRole] &&
            ![role isEqualToString:(__bridge NSString *)kAXTextAreaRole] &&
            ![role isEqualToString:(__bridge NSString *)kAXComboBoxRole]) return false;
        Boolean editable = false;
        return AXUIElementIsAttributeSettable(element, kAXValueAttribute, &editable) == kAXErrorSuccess && editable;
    }
}

// Only write to the secure field owned by the system login window. If focus
// changes, accessibility operations still address that specific element.
bool yunshu_submit_lock_password(const unsigned char *bytes, size_t length, bool submit) {
    @autoreleasepool {
        if (!screenLocked() || !AXIsProcessTrusted()) return false;
        id system = CFBridgingRelease(AXUIElementCreateSystemWide());
        id field = attribute((__bridge AXUIElementRef)system, kAXFocusedUIElementAttribute);
        if (!field || CFGetTypeID((__bridge CFTypeRef)field) != AXUIElementGetTypeID()) return false;
        AXUIElementRef input = (__bridge AXUIElementRef)field;
        pid_t pid = 0;
        if (AXUIElementGetPid(input, &pid) != kAXErrorSuccess || pid <= 0) return false;
        NSRunningApplication *owner = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if (![owner.bundleIdentifier isEqualToString:@"com.apple.loginwindow"] ||
            ![attribute(input, kAXSubroleAttribute) isEqual:(__bridge NSString *)kAXSecureTextFieldSubrole]) return false;
        Boolean writable = false;
        if (AXUIElementIsAttributeSettable(input, kAXValueAttribute, &writable) != kAXErrorSuccess || !writable) return false;
        NSString *password = [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
        if (!password || !screenLocked() ||
            AXUIElementSetAttributeValue(input, kAXValueAttribute, (__bridge CFStringRef)password) != kAXErrorSuccess) return false;
        if (!submit || !screenLocked()) return true;
        // Secure fields do not consistently implement AXConfirm. Send a real
        // Return to loginwindow if its original password field is still focused.
        id focused = attribute((__bridge AXUIElementRef)system, kAXFocusedUIElementAttribute);
        if (!screenLocked() || !focused || !CFEqual((__bridge CFTypeRef)focused, (__bridge CFTypeRef)field)) return false;
        CGEventRef down = CGEventCreateKeyboardEvent(NULL, kVK_Return, true);
        CGEventRef up = CGEventCreateKeyboardEvent(NULL, kVK_Return, false);
        if (down && up) {
            CGEventSetFlags(down, 0);
            CGEventSetFlags(up, 0);
            CGEventPostToPid(pid, down);
            CGEventPostToPid(pid, up);
        }
        bool sent = down && up;
        if (down) CFRelease(down);
        if (up) CFRelease(up);
        return sent;
    }
}
