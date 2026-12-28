#pragma once
#import <Foundation/Foundation.h>

// The identity is opaque. Only cache the local archive for equality checks
// across launches. Never unarchive data supplied by a profile or a backup.
static id approvedCloudIdentity;
static NSString *cloudAccount(NSString *expected) {
    NSFileManager *manager = NSFileManager.defaultManager;
    @synchronized(manager) {
        id token = manager.ubiquityIdentityToken;
        NSData *data = token ? [NSKeyedArchiver archivedDataWithRootObject:token
                                                     requiringSecureCoding:NO
                                                                     error:nil]
                             : nil;
        NSString *current = [data base64EncodedStringWithOptions:0];
        if (expected) {
            approvedCloudIdentity = expected.length && [current isEqual:expected] ? [token copy] : nil;
        }
        return current ?: @"";
    }
}
bool tv_cloud_allowed(void) {
    @autoreleasepool {
        @try {
            NSFileManager *manager = NSFileManager.defaultManager;
            @synchronized(manager) {
                return approvedCloudIdentity && [approvedCloudIdentity isEqual:manager.ubiquityIdentityToken];
            }
        } @catch (__unused NSException *exception) {
            return false;
        }
    }
}

// Keep iCloud state on the sync worker. File coordination and fetching evicted
// files can block, so neither is done as part of painting a window.
static void watchUbiquity(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        [NSNotificationCenter.defaultCenter addObserverForName:NSUbiquityIdentityDidChangeNotification
                                                        object:nil
                                                         queue:NSOperationQueue.mainQueue
                                                    usingBlock:^(__unused NSNotification *n) {
                                                        @synchronized(NSFileManager.defaultManager) {
                                                            approvedCloudIdentity = nil;
                                                        }
                                                        emit(@"cloud-account-changed");
                                                    }];
    });
}

char *tv_cloud(void) {
    @autoreleasepool {
        @try {
            NSFileManager *manager = NSFileManager.defaultManager;
            if (!tv_cloud_allowed())
                return NULL;
            NSURL *container = [manager URLForUbiquityContainerIdentifier:nil];
            if (!container || !tv_cloud_allowed())
                return NULL;
            NSURL *dir = [container URLByAppendingPathComponent:@"Tap2V-v1" isDirectory:YES];
            NSArray *keys =
                @[ NSURLIsRegularFileKey, NSURLIsSymbolicLinkKey, NSURLUbiquitousItemDownloadingStatusKey ];
            NSDirectoryEnumerator *files = [manager enumeratorAtURL:dir
                                         includingPropertiesForKeys:keys
                                                            options:0
                                                       errorHandler:nil];
            NSUInteger wanted = 0;
            for (NSURL *file in files) {
                if (file.pathComponents.count > dir.pathComponents.count + 2) {
                    [files skipDescendants];
                    continue;
                }
                NSDictionary *attrs = [file resourceValuesForKeys:keys error:nil];
                if ([attrs[NSURLIsSymbolicLinkKey] boolValue]) {
                    [files skipDescendants];
                    continue;
                }
                if (![attrs[NSURLIsRegularFileKey] boolValue])
                    continue;
                NSString *state = attrs[NSURLUbiquitousItemDownloadingStatusKey];
                if ([state isEqual:NSURLUbiquitousItemDownloadingStatusNotDownloaded] ||
                    [state isEqual:NSURLUbiquitousItemDownloadingStatusDownloaded]) {
                    [manager startDownloadingUbiquitousItemAtURL:file error:nil];
                    if (++wanted >= 32)
                        break;
                }
            }
            return tv_cloud_allowed() ? strdup(dir.fileSystemRepresentation) : NULL;
        } @catch (__unused NSException *exception) {
            return NULL;
        }
    }
}
