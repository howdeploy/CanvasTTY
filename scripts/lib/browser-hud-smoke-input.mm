#import <AppKit/AppKit.h>
#include <node_api.h>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <set>

namespace {
// The smoke sends one batch at a time on the main thread. Record only inputs
// actually posted, so abort cleanup can run even after the window loses focus.
std::set<CGKeyCode> heldKeys;
bool leftDown = false;
CGPoint lastPoint;

bool PostRelease(CGEventRef event) {
  if (!event) return false;
  CGEventSetFlags(event, 0);
  CGEventPost(kCGHIDEventTap, event);
  CFRelease(event);
  return true;
}

napi_value ReleaseHeld(napi_env env, napi_callback_info) {
  if (leftDown && PostRelease(CGEventCreateMouseEvent(nullptr, kCGEventLeftMouseUp, lastPoint, kCGMouseButtonLeft))) {
    leftDown = false;
  }
  for (auto it = heldKeys.begin(); it != heldKeys.end();) {
    if (PostRelease(CGEventCreateKeyboardEvent(nullptr, *it, false))) it = heldKeys.erase(it);
    else ++it;
  }
  if (leftDown || !heldKeys.empty()) {
    napi_throw_error(env, nullptr, "Could not release all macOS HUD smoke input");
    return nullptr;
  }
  napi_value result;
  napi_get_undefined(env, &result);
  return result;
}

napi_value Send(napi_env env, napi_callback_info info) {
  @autoreleasepool {
    size_t count = 6;
    napi_value args[6];
    void* bytes;
    size_t size;
    char operation[16];
    double x, y, value;
    uint32_t modifiers;
    napi_get_cb_info(env, info, &count, args, nullptr, nullptr);
    if (count != 6 || ![NSThread isMainThread]
        || napi_get_buffer_info(env, args[0], &bytes, &size) != napi_ok || size != sizeof(void*)
        || napi_get_value_string_utf8(env, args[1], operation, sizeof(operation), nullptr) != napi_ok
        || napi_get_value_double(env, args[2], &x) != napi_ok || !std::isfinite(x)
        || napi_get_value_double(env, args[3], &y) != napi_ok || !std::isfinite(y)
        || napi_get_value_double(env, args[4], &value) != napi_ok || !std::isfinite(value)
        || napi_get_value_uint32(env, args[5], &modifiers) != napi_ok) {
      napi_throw_type_error(env, nullptr, "Invalid macOS HUD smoke input");
      return nullptr;
    }
    void* pointer;
    std::memcpy(&pointer, bytes, size);
    NSView* root = (__bridge NSView*)pointer;
    NSWindow* owner = root.window;
    NSPoint local = [root convertPoint:NSMakePoint(x, root.isFlipped ? y : NSHeight(root.bounds) - y) toView:nil];
    NSView* content = owner.contentView;
    if (std::strcmp(operation, "hit") == 0) {
      NSView* view = [content hitTest:[content.superview convertPoint:local fromView:nil]];
      napi_value result;
      napi_create_bigint_uint64(env, reinterpret_cast<uintptr_t>((__bridge void*)view), &result);
      return result;
    }
    if (!CGPreflightPostEventAccess()) {
      napi_throw_error(env, nullptr, "This launcher has no macOS event-posting access. Use the manual HUD procedure.");
      return nullptr;
    }
    if (!owner.isKeyWindow || !NSApp.isActive) {
      napi_throw_error(env, nullptr, "Focus is outside the isolated macOS smoke window");
      return nullptr;
    }

    CGEventRef event;
    if (std::strcmp(operation, "keyDown") == 0 || std::strcmp(operation, "keyUp") == 0) {
      event = CGEventCreateKeyboardEvent(nullptr, static_cast<CGKeyCode>(value), std::strcmp(operation, "keyDown") == 0);
    } else {
      NSPoint screen = [owner convertPointToScreen:local];
      if ([NSWindow windowNumberAtPoint:screen belowWindowWithWindowNumber:0] != owner.windowNumber) {
        napi_throw_error(env, nullptr, "Pointer is outside the isolated macOS smoke window");
        return nullptr;
      }
      const CGPoint point = CGPointMake(screen.x, NSHeight(NSScreen.screens.firstObject.frame) - screen.y);
      if (std::strcmp(operation, "wheel") == 0) {
        event = CGEventCreateScrollWheelEvent(nullptr, kCGScrollEventUnitLine, 1, value < 0 ? -1 : 1);
        if (event) CGEventSetLocation(event, point);
      } else {
        CGEventType type;
        if (std::strcmp(operation, "down") == 0) type = kCGEventLeftMouseDown;
        else if (std::strcmp(operation, "up") == 0) type = kCGEventLeftMouseUp;
        else if (std::strcmp(operation, "move") == 0) type = (modifiers & 4) ? kCGEventLeftMouseDragged : kCGEventMouseMoved;
        else {
          napi_throw_type_error(env, nullptr, "Unknown macOS HUD smoke input");
          return nullptr;
        }
        event = CGEventCreateMouseEvent(nullptr, type, point, kCGMouseButtonLeft);
        if (event && (type == kCGEventLeftMouseDown || type == kCGEventLeftMouseUp)) {
          CGEventSetIntegerValueField(event, kCGMouseEventClickState, 1);
        }
      }
    }
    if (!event) {
      napi_throw_error(env, nullptr, "Could not create macOS HUD smoke event");
      return nullptr;
    }
    CGEventFlags flags = 0;
    if (modifiers & 1) flags |= kCGEventFlagMaskAlternate;
    if (modifiers & 2) flags |= kCGEventFlagMaskControl;
    if (modifiers & 8) flags |= kCGEventFlagMaskShift;
    CGEventSetFlags(event, flags);
    CGEventPost(kCGHIDEventTap, event);
    if (std::strcmp(operation, "keyDown") == 0) heldKeys.insert(static_cast<CGKeyCode>(value));
    if (std::strcmp(operation, "keyUp") == 0) heldKeys.erase(static_cast<CGKeyCode>(value));
    if (std::strcmp(operation, "down") == 0) leftDown = true;
    if (std::strcmp(operation, "up") == 0) leftDown = false;
    if (leftDown && (std::strcmp(operation, "down") == 0 || std::strcmp(operation, "move") == 0)) {
      lastPoint = CGEventGetLocation(event);
    }
    CFRelease(event);
    napi_value result;
    napi_get_undefined(env, &result);
    return result;
  }
}

napi_value Init(napi_env env, napi_value exports) {
  napi_value send;
  napi_create_function(env, "send", NAPI_AUTO_LENGTH, Send, nullptr, &send);
  napi_set_named_property(env, exports, "send", send);
  napi_value releaseHeld;
  napi_create_function(env, "releaseHeld", NAPI_AUTO_LENGTH, ReleaseHeld, nullptr, &releaseHeld);
  napi_set_named_property(env, exports, "releaseHeld", releaseHeld);
  return exports;
}
}

NAPI_MODULE(NODE_GYP_MODULE_NAME, Init)
