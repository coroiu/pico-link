#import <Foundation/Foundation.h>
#import <dlfcn.h>
typedef void (^CB)(NSDictionary*);
int main(){ void*h=dlopen("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote",RTLD_NOW);
 printf("dlopen=%p\n",h);
 void(*f)(dispatch_queue_t,CB)=dlsym(h,"MRMediaRemoteGetNowPlayingInfo"); printf("sym=%p\n",f);
 dispatch_semaphore_t s=dispatch_semaphore_create(0);
 f(dispatch_get_main_queue(),^(NSDictionary*d){ printf("keys=%lu\n",(unsigned long)d.count);
  for(NSString*k in d){ id v=d[k]; printf("%s : %s\n",k.UTF8String,[v isKindOfClass:NSData.class]?[NSString stringWithFormat:@"NSData %lu bytes",(unsigned long)[v length]].UTF8String:[[v description] UTF8String]);}
  exit(0);});
 dispatch_after(dispatch_time(DISPATCH_TIME_NOW,5*NSEC_PER_SEC),dispatch_get_main_queue(),^{printf("timeout no callback\n");exit(1);});
 [[NSRunLoop mainRunLoop] run]; }
