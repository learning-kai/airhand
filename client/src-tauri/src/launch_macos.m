#import <Foundation/Foundation.h>
#import <CoreServices/CoreServices.h>
#include <stdbool.h>

// SMAppService launches at login carry this property in the open-application event.
// A normal Finder launch should show a window, including when the app has no configuration.
bool airhand_launched_at_login(void) {
    NSAppleEventDescriptor *event = NSAppleEventManager.sharedAppleEventManager.currentAppleEvent;
    return event.eventID == kAEOpenApplication &&
           [event paramDescriptorForKeyword:keyAEPropData].enumCodeValue == keyAELaunchedAsLogInItem;
}
